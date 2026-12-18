#!/usr/bin/env python3
"""Compile once for Java 8, then compare named observations from OpenJDK and Tomato."""

import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "jre/src"
TESTS = SRC / "tomato/test"


def regression_probe(work):
    # Cover the public static int tests actually registered in the shared entry point.
    calls = []
    entry = (TESTS / "Test.java").read_text(encoding="utf-8")
    pattern = r'^\s*report(?:Test)?\([^,]+,\s*(\w+Test)\.(test\w*)\(\)\);'
    for cls, method in re.findall(pattern, entry, re.M):
        source = (TESTS / (cls + ".java")).read_text(encoding="utf-8")
        if re.search(rf"public\s+static\s+int\s+{method}\s*\(\s*\)", source):
            calls.append(f"{cls}.{method}")
    lines = [f'emit("{name}", {name}());' for name in calls]
    (work / "RegressionProbe.java").write_text("""
package tomato.test;
public class RegressionProbe {
    static void emit(String name, int result) {
        StringHelper.print20240503("@@test/" + name + "=" + result);
        if (result != Result.SUCCESS) throw new AssertionError(name);
    }
    public static void main(String[] args) throws Exception {
""" + "\n".join(lines) + "\n    }\n}\n", encoding="utf-8")
    return len(calls)


def wide_probe(work):
    # Keep the very large source out of the repository. Force both directions of goto_w.
    locals_ = "\n".join(f"int pad{i} = {i};" for i in range(256))
    body = "n++;\n" * 11000
    (work / "WideProbe.java").write_text("""
package tomato.test;
public class WideProbe {
    static long locals(int x) {
        %s
        int i = x;
        long l = 4294967297L;
        float f = 2.5f;
        double d = -3.25;
        Object ref = new Object();
        i += 300;
        i -= 401;
        return l + i + (long)(f * 4) + (long)(d * 4) + (ref == null ? 0 : 1) + pad254;
    }
    static int jump(int rounds) {
        int n = 0;
        while (rounds-- > 0) {
            %s
        }
        return n;
    }
    public static void main(String[] args) {
        StringHelper.print20240503("@@wide/locals=" + locals(23));
        StringHelper.print20240503("@@wide/skip=" + jump(0));
        StringHelper.print20240503("@@wide/loop=" + jump(2));
    }
}
""" % (locals_, body), encoding="utf-8")
    return 3


def compile_tests(work, gson, spring=None):
    suites = {"ComparisonMatrixTest": 328, "RegexMatrixTest": 196,
              "TypeMatrixTest": 196, "ReflectArrayMatrixTest": 400,
              "NetworkProbe": 14, "AnnotationProbe": 8, "NioProbe": 414, "ZipProbe": 31,
              "ArithmeticProbe": 220, "RuntimeApiProbe": 22,
              "RegressionProbe": regression_probe(work), "WideProbe": wide_probe(work)}
    classes = work / "classes"
    classes.mkdir()
    shutil.copyfile(ROOT / "jre/lib/rt.jar", work / "rt.jar")
    subprocess.run(["javac", "-encoding", "UTF-8", "-d", work, ROOT / "jre/tools/RuntimeData.java"], check=True)
    roots = [SRC, ROOT / "tests/java", work]
    libraries = []
    if gson:
        roots.append(ROOT / "tests/gson")
        libraries.append(gson)
        suites.update(GsonProbe=2, GsonObjectProbe=3)
    if spring:
        for module in ("core", "jcl", "beans", "aop", "expression", "context"):
            libraries.append((spring / f"spring-{module}-5.3.39.jar").resolve(strict=True))
        suites["SpringProbe"] = 13
    classpath = ["-cp", os.pathsep.join(map(str, libraries))] if libraries else []
    sources = [str(p) for path in roots
               for p in sorted(path.rglob("*.java"))]
    subprocess.run(["javac", "-encoding", "UTF-8", "-source", "8", "-target", "8",
                    "-bootclasspath", "rt.jar", "-d", "classes", *classpath, *sources],
                   cwd=work, check=True)
    if spring:
        # Exercise MethodParameters without changing the bytecode of the default suites.
        subprocess.run(["javac", "-encoding", "UTF-8", "-source", "8", "-target", "8",
                        "-bootclasspath", "rt.jar", "-parameters", "-d", "classes", *classpath,
                        str(ROOT / "tests/spring/SpringProbe.java")], cwd=work, check=True)
    subprocess.run(["jar", "cf", "rt-mod.jar", "-C", "classes", "."], cwd=work, check=True)
    subprocess.run(["java", "-cp", work, "RuntimeData", work / "lib", work / "rt-mod.jar"], check=True)
    # Both VMs use the same Java 8 classes and Spring factory declarations.
    for path in libraries:
        with ZipFile(path) as library, ZipFile(work / "rt-mod.jar", "a") as runtime:
            for entry in library.infolist():
                name = entry.filename
                if name == "META-INF/spring.factories" or (
                    name.startswith(("com/google/gson/", "org/springframework/", "org/apache/commons/logging/"))
                    and name.endswith(".class")
                ):
                    runtime.writestr(name, library.read(entry))
    return suites


def observe(work, command, timeout):
    # A trace-enabled interpreter can print millions of instruction lines.
    with tempfile.TemporaryFile() as out:
        proc = subprocess.run(command, cwd=work, stdout=out, stderr=subprocess.PIPE,
                              timeout=timeout)
        if proc.returncode:
            raise RuntimeError(f"{command[-1]} exited {proc.returncode}\n"
                               + proc.stderr.decode(errors="replace")[-1800:])
        out.seek(0)
        result = {}
        for raw in out:
            if raw.startswith(b"tomato/test/") and raw.rstrip().endswith(b" failed"):
                raise RuntimeError(f"{command[-1]}: {raw.decode().strip()}")
            if not raw.startswith(b"@@"):
                continue
            key, sep, value = raw[2:].decode("utf-8").rstrip("\r\n").partition("=")
            if not key or not sep or not value or key in result:
                raise RuntimeError(f"Malformed or duplicate observation: {raw!r}")
            result[key] = value
        return result


def compare(work, binary, suite, count, timeout):
    name = "tomato.test." + suite
    expected = observe(work, ["java", "-cp", "rt-mod.jar", name], timeout)
    if not expected or len(expected) != count:
        raise RuntimeError(f"{suite}: expected {count} OpenJDK observations, got {len(expected)}")
    actual = observe(work, [binary, name.replace(".", "/")], timeout)
    for key in dict.fromkeys([*expected, *actual]):
        if expected.get(key) != actual.get(key):
            raise RuntimeError(f"{suite} {key}: OpenJDK={expected.get(key)!r}, "
                               f"Tomato={actual.get(key)!r}")
    print(f"{suite}: {count} matched")


def compare_jar(work, binary, timeout):
    source = ROOT / "tests/launcher/JarProbe.java"
    classes = work / "app"
    classes.mkdir()
    subprocess.run(["javac", "--release", "8", "-d", classes, source], check=True)
    with ZipFile(work / "app.jar", "w") as jar:
        jar.writestr("META-INF/MANIFEST.MF",
                     "Manifest-Version: 1.0\r\nMain-Class: demo.Jar\r\n Probe\r\n\r\n")
        jar.writestr("demo/value.txt", b"T")
        jar.writestr("demo/中文.txt", bytes(range(256)) * 4, compress_type=ZIP_DEFLATED)
        for file in classes.rglob("*.class"):
            jar.write(file, file.relative_to(classes).as_posix())
    for args in ([], ["番茄", "", "-Xmx4m", "two words"]):
        options = ["-jar", "app.jar", *args]
        expected = observe(work, ["java", *options], timeout)
        for invocation in (options, options[1:]):
            actual = observe(work, [binary, *invocation], timeout)
            if len(expected) != 7 or actual != expected:
                raise RuntimeError(f"JarProbe {invocation}: OpenJDK={expected!r}, Tomato={actual!r}")

    # A per-entry attribute must never be used as the application entry point.
    with ZipFile(work / "invalid.jar", "w") as jar:
        jar.writestr("META-INF/MANIFEST.MF",
                     "Manifest-Version: 1.0\r\n\r\nName: demo/Other.class\r\nMain-Class: demo.Other\r\n\r\n")
    invalid = subprocess.run([binary, "-jar", "invalid.jar"], cwd=work,
                             capture_output=True, timeout=timeout)
    if invalid.returncode != 2 or invalid.stdout or b"Main-Class" not in invalid.stderr:
        raise RuntimeError(f"JarProbe: unexpected manifest handling: {invalid!r}")
    print("JarProbe: 14 matched")
    return 14


def compare_invalid_bytecode(work, binary, timeout):
    # With -g:none, empty main has one instruction and no nested Code attributes.
    source = work / "Broken.java"
    source.write_text("public class Broken { public static void main(String[] args) {} }")
    subprocess.run(["javac", "--release", "8", "-g:none", source], check=True)
    data = source.with_suffix(".class").read_bytes()
    empty_main = bytes.fromhex("0000 0001 00000001 b1 0000 0000")
    if data.count(empty_main) != 1:
        raise RuntimeError("Cannot locate empty main method")
    # iadd, unknown instruction, truncated ldc2_w/invocations, ireturn, fall-through
    opcodes = [0x60, 0xff, 0x14, 0xb8, 0xb9, 0xac, 0x00]
    for op in opcodes:
        code = empty_main[:8] + bytes([op]) + empty_main[9:]
        with ZipFile(work / "broken.jar", "w") as jar:
            jar.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\nMain-Class: Broken\n\n")
            jar.writestr("Broken.class", data.replace(empty_main, code))
        for exe in ("java", binary):
            result = subprocess.run([exe, "-jar", "broken.jar"], cwd=work,
                                    capture_output=True, timeout=timeout)
            if (result.returncode != 1 or result.stdout or b"java.lang.VerifyError" not in result.stderr
                    or b"panicked" in result.stderr):
                raise RuntimeError(f"Invalid opcode test {op:#x}: {result!r}")
    print(f"InvalidBytecode: {len(opcodes)} matched")
    return len(opcodes)


def compare_streams(work, binary, timeout):
    def read(command):
        result = subprocess.run(command, cwd=work, input="你好🍅\n".encode(),
                                capture_output=True, timeout=timeout, check=True)
        # No launcher banners or implicit test reports may leak into Java output.
        return result.stdout.splitlines(), result.stderr.splitlines()

    expected = read(["java", "-Dfile.encoding=UTF-8", "-cp", "rt-mod.jar",
                     "tomato.test.StandardStreamsProbe"])
    actual = read([binary, "tomato/test/StandardStreamsProbe"])
    if list(map(len, expected)) != [3, 1] or actual != expected:
        raise RuntimeError(f"StandardStreamsProbe: OpenJDK={expected!r}, Tomato={actual!r}")
    print("StandardStreamsProbe: 4 matched")
    return 4


def compare_uncaught(work, binary, timeout):
    def trace(command):
        result = subprocess.run(command, cwd=work, capture_output=True, timeout=timeout)
        if result.returncode != 1 or not result.stderr.startswith(b'Exception in thread "main"'):
            raise RuntimeError(f"Expected uncaught exception, got {result.stderr[-1000:]!r}")
        return result.stderr.splitlines()

    expected = trace(["java", "-cp", "rt-mod.jar", "tomato.test.UncaughtProbe"])
    actual = trace([binary, "tomato/test/UncaughtProbe"])
    if expected != actual:
        raise RuntimeError(f"UncaughtProbe: OpenJDK={expected!r}, Tomato={actual!r}")
    print("UncaughtProbe: 1 matched")
    return 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, help="use an existing Tomato executable")
    parser.add_argument("--timeout", type=int, default=30, help="seconds per VM per suite")
    parser.add_argument("--gson", type=Path, help="run optional probes with a local Gson 2.9.0 jar")
    parser.add_argument("--spring", type=Path, help="directory containing Spring 5.3.39 jars")
    args = parser.parse_args()
    binary = args.tomato
    if not binary:
        subprocess.run(["cargo", "build", "--locked", "--bin", "tomato", "--target-dir", "target"],
                       cwd=ROOT, check=True)
        binary = ROOT / "target/debug/tomato"
    binary = binary.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="tomato-diff-") as directory:
        work = Path(directory)
        suites = compile_tests(work, args.gson.resolve(strict=True) if args.gson else None, args.spring)
        for suite, count in suites.items():
            compare(work, binary, suite, count, args.timeout)
        jar = compare_jar(work, binary, args.timeout)
        invalid = compare_invalid_bytecode(work, binary, args.timeout)
        streams = compare_streams(work, binary, args.timeout)
        uncaught = compare_uncaught(work, binary, args.timeout)
        print(f"Total: {sum(suites.values()) + streams + uncaught + jar + invalid} matched")


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, subprocess.SubprocessError, OSError) as error:
        sys.exit(str(error))
