#!/usr/bin/env python3
"""Compile once for Java 8, then compare named observations from OpenJDK and Tomato."""

import argparse
import os
from pathlib import Path
import re
import shutil
import struct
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
              "NetworkProbe": 17, "AnnotationProbe": 12, "NioProbe": 421, "ZipProbe": 31,
              "ObjectStreamProbe": 5, "ArithmeticProbe": 220, "RuntimeApiProbe": 34,
              "StringProbe": 34, "InvokeProbe": 14,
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
    subprocess.run(["jar", "cf", "tomato-tests.jar", "-C", "classes", "."], cwd=work, check=True)
    env = os.environ.copy()
    if (ROOT / "bin/lib/rt.jar").is_file():
        env.setdefault("TOMATO_JAVA8_HOME", str(ROOT / "bin"))
    subprocess.run(["java", "-cp", work, "RuntimeData", work / "lib", work / "tomato-tests.jar"],
                   check=True, env=env)
    # Both VMs use the same Java 8 classes and Spring factory declarations.
    for path in libraries:
        with ZipFile(path) as library, ZipFile(work / "tomato-tests.jar", "a") as runtime:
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
    # Keep application arguments distinct from the options exposed by RuntimeMXBean.
    options, args = (["-Xmx64m"], ["-Xmx12m"]) if suite == "RuntimeApiProbe" else ([], [])
    expected = observe(work, ["java", *options, "-cp", "tomato-tests.jar", name, *args], timeout)
    if not expected or len(expected) != count:
        raise RuntimeError(f"{suite}: expected {count} OpenJDK observations, got {len(expected)}")
    actual = observe(work, [binary, *options, name.replace(".", "/"), *args], timeout)
    for key in dict.fromkeys([*expected, *actual]):
        if expected.get(key) != actual.get(key):
            raise RuntimeError(f"{suite} {key}: OpenJDK={expected.get(key)!r}, "
                               f"Tomato={actual.get(key)!r}")
    print(f"{suite}: {count} matched")


def compare_main(work, binary, timeout):
    # Invalid entry points must fail before any application initializer runs.
    cases = {
        "Child": [b"parent", b"child", b"main arg"],
        "Hidden": [b"parent", b"hidden"],
        "Entry": [b"interface"],
        "Invalid": [], "Private": [], "Instance": [], "WrongReturn": [], "Implements": [],
    }
    for suffix, lines in cases.items():
        name = "tomato.test.MainProbe$" + suffix
        for vm in (["java", "-cp", "tomato-tests.jar"], [binary]):
            proc = subprocess.run([*vm, name, "arg"], cwd=work, capture_output=True, timeout=timeout)
            if (proc.returncode != (0 if lines else 1) or proc.stdout.splitlines() != lines
                    or (not lines and b"main" not in proc.stderr) or b"panicked" in proc.stderr):
                raise RuntimeError(f"{name}: unexpected launch result: {proc!r}")
    # A valid native entry initializes the launch class before native binding fails.
    native = {"Native": [b"native"], "NativeChild": [b"native", b"child"]}
    for suffix, lines in native.items():
        name = "tomato.test.MainProbe$" + suffix
        for vm in (["java", "-cp", "tomato-tests.jar"], [binary]):
            proc = subprocess.run([*vm, name], cwd=work, capture_output=True, timeout=timeout)
            if (proc.returncode != 1 or proc.stdout.splitlines() != lines
                    or b"java.lang.UnsatisfiedLinkError" not in proc.stderr
                    or b"MainProbe$Native.main(Native Method)" not in proc.stderr):
                raise RuntimeError(f"{name}: unexpected native launch result: {proc!r}")
    # The launcher reports <clinit> failures before main, then wakes joiners.
    failures = ("Broken", "FailingWithWorker")
    for suffix in failures:
        name = "tomato.test.MainProbe$" + suffix
        expected = subprocess.run(["java", "-cp", "tomato-tests.jar", name], cwd=work,
                                  capture_output=True, timeout=timeout)
        if expected.returncode != 1 or b"<clinit>" not in expected.stderr:
            raise RuntimeError(f"{name}: unexpected OpenJDK failure: {expected!r}")
        for options in (["-Xint"], ["-Xjit-tiered", "-Xgc:concurrent"]):
            proc = subprocess.run([binary, *options, name], cwd=work,
                                  capture_output=True, timeout=timeout)
            if (proc.returncode != 1 or proc.stdout.splitlines() != expected.stdout.splitlines()
                    or proc.stderr.splitlines() != expected.stderr.splitlines()):
                raise RuntimeError(f"{name}: OpenJDK={expected!r}, Tomato={proc!r}")
    count = len(cases) + len(native) + len(failures)
    print(f"MainProbe: {count} matched")
    return count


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


def compare_verifier(work, binary, timeout):
    # Replace a method that is never called. Neither <clinit> nor main may run on failure.
    source = work / "VerifyProbe.java"
    cases = "".join(f"case {i}: return {i};" for i in range(140))
    source.write_text("""
import java.nio.file.Files;
import java.nio.file.Paths;

public class VerifyProbe {
    static { System.out.println("static ran"); }
    static int unused(int x) { return 1; }
    static String unusedText() { return "mutf8"; }
    static int choose(boolean b) { return b ? 1 : 2; }
    static int largeSwitch(int x) { switch (x) {
""" + cases + """
        default: return -1;
    }}
    public static void main(String[] args) {
        if (largeSwitch(139) != 139 || choose(false) != 2) throw new AssertionError();
        System.out.println("main ran");
    }
}

class VerifyLoader extends ClassLoader {
    void define(byte[] bytes) {
        defineClass(null, bytes, 0, bytes.length).getDeclaredMethods();
    }
    public static void main(String[] args) throws Exception {
        byte[] broken = Files.readAllBytes(Paths.get("broken.class"));
        try {
            new VerifyLoader().define(broken);
            throw new AssertionError("missing VerifyError");
        } catch (VerifyError expected) {
            new VerifyLoader().define(Files.readAllBytes(Paths.get("valid.class")));
            System.out.println("tomato/test/VerifyLoader passed");
        }
    }
}
""")
    subprocess.run(["javac", "--release", "8", "-g:none", source], check=True)
    original = source.with_suffix(".class").read_bytes()
    unused = bytes.fromhex("0000000e 0001 0001 00000002 04ac 0000 0000")
    choose = bytes.fromhex("1a 990007 04 a70004 05 ac 0000 0001")
    if original.count(unused) != 1 or original.count(choose) != 1:
        raise RuntimeError("Cannot locate verifier fixture")
    start = original.index(choose) + len(choose)
    map_index = original[start:start + 2]
    count = 0

    def check(label, contents, error="VerifyError", main="VerifyProbe"):
        nonlocal count
        with ZipFile(work / "verifier.jar", "w") as jar:
            jar.writestr("META-INF/MANIFEST.MF", f"Manifest-Version: 1.0\nMain-Class: {main}\n\n")
            jar.writestr(main + ".class", contents)
        for command in (["java"], [binary, "-Xint"], [binary, "-Xjit"], [binary, "-Xjit-tiered"]):
            p = subprocess.run([*command, "-jar", "verifier.jar"], cwd=work,
                               capture_output=True, timeout=timeout)
            if error:
                ok = (p.returncode == 1 and not p.stdout and ("java.lang." + error).encode() in p.stderr)
            elif main == "VerifyLoader":
                ok = p.returncode == 0 and p.stdout.splitlines() == [b"tomato/test/VerifyLoader passed"]
            else:
                ok = p.returncode == 0 and p.stdout.splitlines() == [b"static ran", b"main ran"]
            if not ok or b"panicked" in p.stderr:
                raise RuntimeError(f"VerifyProbe {label}: {command} returned {p.returncode}, "
                                   f"stdout={p.stdout!r}, stderr={p.stderr[:450]!r}")
        count += 1

    def method(body, frames=None, handlers="", stack=2, locals_=2, version=52):
        code = bytes.fromhex(body)
        table = bytes.fromhex(handlers)
        data = struct.pack(">HHI", stack, locals_, len(code)) + code
        data += struct.pack(">H", len(table) // 8) + table + struct.pack(">H", frames is not None)
        if frames is not None:
            maps = bytes.fromhex(frames)
            data += map_index + struct.pack(">I", len(maps)) + maps
        modified = original.replace(unused, struct.pack(">I", len(data)) + data)
        return modified[:6] + struct.pack(">H", version) + modified[8:]

    check("valid switch with 140 cases", original, None)
    # Even an unused string must be checked before the class initializer runs.
    marker = b"\x01\x00\x05mutf8"
    if original.count(marker) != 1:
        raise RuntimeError("Cannot locate modified UTF-8 fixture")

    def with_utf8(encoded, version=52):
        payload = bytes.fromhex(encoded)
        entry = struct.pack(">BH", 1, len(payload)) + payload
        return original[:6] + struct.pack(">H", version) + original[8:].replace(marker, entry)

    check("encoded NUL and surrogate pair", with_utf8("c080 eda0bd edb880"), None)
    for encoded in ("00", "80", "c081", "c1bf", "e09fbf", "c2", "e180", "c241",
                    "e14180", "e18041", "f09f9880", "ff"):
        check("invalid modified UTF-8 " + encoded, with_utf8(encoded), "ClassFormatError")
    check("legacy overlong encoding", with_utf8("c081 e09fbf", 47), None)
    check("overlong encoding since version 48", with_utf8("c081", 48), "ClassFormatError")
    check("unused float returned as int", method("0c ac"))
    check("jump into operand", method("a70001 04ac", "0001 03"))
    check("jump past end", method("a70003"))
    check("jump before start", method("c8 ffffffff"))
    check("truncated wide", method("c4 15 00"))
    check("fall through", method("04"))
    check("stack overflow", method("09 58 04 ac", stack=1))
    check("split long", method("09 57 ac"))
    check("wide local tail", method("09 3f 1b ac"))
    check("out of bounds local", method("04 3d 04 ac"))
    check("dead block needs frame", method("04 ac 05 ac"))
    check("missing map", method("1a 990004 04 ac"))
    check("branch to entry without frame", method("a70000"))
    check("loop with explicit entry", method("a70000", "0001 00"), None)
    check("bad tableswitch target", method("1a aa 0000 00000013 00000000 00000000 00000001 04ac", "0001 14"))
    check("unordered lookupswitch", method("1a ab 0000 0000001b 00000002 00000002 0000001b 00000001 0000001b 04ac", "0001 1c"))
    check("wrong ldc category", method("14 0002 58 04ac"))
    check("invalid constant kind", method("b20001 57 04ac"))
    # javac's first Methodref and Class here are Object.<init> and Object.
    if original[10:15] != bytes.fromhex("0a00020003"):
        raise RuntimeError("Unexpected verifier constant pool layout")
    check("cast before construction", method("bb0002 c00002 57 04ac"))
    check("identity before construction", method("bb0002 c60003 04ac", "0001 06"), None)
    check("monitor before construction", method("bb0002 c2 04ac"), None)
    check("constructor on initialized object", method("bb0002 59 b70001 b70001 04 ac"))
    check("constructor initializes local alias", method("bb0002 59 4c b70001 2b c0 0002 57 04ac"), None)
    check("uninitialized alias at merge", method("bb0002 a70003 b70001 04ac", "0001 46 08 0000"), None)
    check("exception from constructor leaves unusable alias", method(
        "bb0002 59 4c b70001 04 ac 57 2b b70001 05 ac",
        "0001 ff000a 0002 01 08 0000 0001 07 0002", "0005 0008 000a 0000"))
    check("only Throwable can be thrown", method("bb0002 59 b70001 bf"))
    check("handler catches non Throwable", method("04 ac 57 05 ac", "0001 42 07 0002", "0000 0001 0002 0002"))
    check("handler receives Throwable", method("04 ac 57 05 ac", "0001 42 07 0002", "0000 0001 0002 0000"), None)
    check("stack map local limit", method("a70003 04ac", "0001 fc0003 04"), "ClassFormatError")
    check("stack map stack limit", method("a70003 04ac", "0001 43 04", stack=1), "ClassFormatError")
    both = "1a 990007 04 a70004 05 ac"
    frames = "0002 08 40 01"
    check("two paths", method(both, frames), None)
    check("legacy inferred frames", method(both, version=49), None)
    check("legacy bad merge", method(both.replace("05", "0b"), version=49))
    check("different stack height", method(both.replace("05", "00"), frames))
    check("different stack type", method(both.replace("05", "0b"), frames))
    check("wrong frame type", method(both, "0002 08 40 02"))
    check("map inside operand", method(both, "0002 07 41 01"))
    check("missing local on one path", method("1a 990005 04 3c 1b ac", "0001 fc0006 01"))
    check("truncated frame", method(both, "0002 08 40"), "ClassFormatError")
    check("invalid frame tag", method(both, "0001 80"), "ClassFormatError")
    check("extra frame bytes", method(both, frames + " 00"), "ClassFormatError")
    check("bad uninitialized offset", method(both, "0002 08 40 08 0000"), "ClassFormatError")
    check("handler without exception", method("04 ac 05 ac", "0001 02", "0000 0001 0002 0000"))
    check("handler in operand", method("10 01 ac", "0000", "0000 0002 0001 0000"), "ClassFormatError")
    check("chop wide local", method("09 40 a70003 a70003 04ac", "0002 fc0005 04 fa0002", locals_=3), None)
    check("extended frames", method(both, "0002 fb0008 f70000 01"), None)
    check("full frame", method(both, "0002 08 ff0000 0001 01 0001 01"), None)
    ctor = bytes.fromhex("00000005 2a b70001 b1")
    if original.count(ctor) != 1:
        raise RuntimeError("Cannot locate Object constructor call")
    check("constructor skips super", original.replace(ctor, bytes.fromhex("00000005 00 000000 b1")))
    (work / "broken.class").write_bytes(method("0c ac"))
    (work / "valid.class").write_bytes(original)
    check("catch VerifyError in Java", (work / "VerifyLoader.class").read_bytes(), None, "VerifyLoader")
    print(f"VerifyProbe: {count} matched in 3 modes")
    return count


def compare_invalid_bytecode(work, binary, timeout):
    # With -g:none, empty main has one instruction and no nested Code attributes.
    source = work / "Broken.java"
    source.write_text("public class Broken { public volatile int value; public static void main(String[] args) {} }")
    subprocess.run(["javac", "--release", "8", "-g:none", source], check=True)
    data = source.with_suffix(".class").read_bytes()
    empty_main = bytes.fromhex("0000000d 0000 0001 00000001 b1 0000 0000")
    if data.count(empty_main) != 1:
        raise RuntimeError("Cannot locate empty main method")

    def with_code(body):
        # Code length, max_stack, max_locals, bytecode length, instructions, two empty tables.
        code = struct.pack(">IHHI", 12 + len(body), 4, 4, len(body)) + body + bytes(4)
        return data.replace(empty_main, code)

    def check(label, contents, error):
        with ZipFile(work / "broken.jar", "w") as jar:
            jar.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\nMain-Class: Broken\n\n")
            jar.writestr("Broken.class", contents)
        for exe in ("java", binary):
            result = subprocess.run([exe, "-jar", "broken.jar"], cwd=work,
                                    capture_output=True, timeout=timeout)
            if (result.returncode != 1 or result.stdout or error not in result.stderr
                    or b"panicked" in result.stderr):
                raise RuntimeError(f"Invalid bytecode {label}: {result!r}")

    cases = {
        "iadd": "60", "unknown": "ff", "ldc2_w": "14", "invokestatic": "b8",
        "invokeinterface": "b9", "ireturn": "ac", "fall-through": "00",
        "fastore into int[]": "04 bc 0a 03 0b 51 b1",
        "faload from int[]": "04 bc 0a 03 30 57 b1",
        "iastore with float": "04 bc 0a 03 0b 4f b1",
        "long array index": "04 bc 0a 09 2e 57 b1",
        "long array length": "09 bc 0a 57 b1",
        "int return from void main": "03 ac",
        "new": "bb", "checkcast": "c0", "instanceof": "c1",
        "uninitialized iload": "1b 57 b1", "uninitialized iinc": "84 01 01 b1",
        "uninitialized wide iinc": "c4 84 00 01 00 01 b1",
        "long as double": "09 40 27 58 b1", "double as long": "0e 48 1f 58 b1",
        "overwritten second slot": "09 40 03 3d 1f 58 b1",
    }
    for label, body in cases.items():
        check(label, with_code(bytes.fromhex(body)), b"java.lang.VerifyError")
    # No interfaces, one public volatile field without attributes, two methods.
    # Leave the name and descriptor indices assigned by javac untouched.
    fields = list(re.finditer(rb"\x00\x00\x00\x01\x00\x41....\x00\x00\x00\x02", data, re.S))
    if len(fields) != 1:
        raise RuntimeError("Cannot locate Broken.value")
    flags = fields[0].start() + 4
    broken_classes = {
        "final volatile field": data[:flags] + struct.pack(">H", 0x0051) + data[flags + 2:],
        "missing attribute count": data[:-1],
        "truncated constant pool": data[:25],
        "empty constant pool": data[:8] + bytes(2) + data[10:],
        "missing argument slot": data.replace(empty_main, empty_main[:6] + bytes(2) + empty_main[8:]),
        "extra class bytes": data + b"\x00",
        "short Code attribute": data.replace(empty_main, bytes.fromhex("00000001 00")),
    }
    for label, contents in broken_classes.items():
        check(label, contents, b"java.lang.ClassFormatError")
    # Keep the invokestatic index generated by javac. Replace its null argument with
    # nop (missing argument) or iconst_0 (wrong type), without changing code size.
    source.write_text("public class Broken { public static void main(String[] args) {"
                      "System.identityHashCode(null); } }")
    subprocess.run(["javac", "--release", "8", "-g:none", source], check=True)
    native = source.with_suffix(".class").read_bytes()
    call = bytes.fromhex("00000006 01 b8")
    if native.count(call) != 1:
        raise RuntimeError("Cannot locate identityHashCode call")
    for label, op in [("missing native argument", 0x00), ("wrong native argument", 0x03)]:
        altered = native.replace(call, call[:4] + bytes([op, 0xb8]))
        check(label, altered, b"java.lang.VerifyError")
    count = len(cases) + len(broken_classes) + 2
    print(f"InvalidBytecode: {count} matched")
    return count


def compare_linkage(work, binary, timeout):
    # Compile against a public API. Only replace the library in the runtime JAR.
    base = work / "linkage"
    base.mkdir()
    main = 'public static void main(String[] args) { System.out.println("main ran"); }'

    def compile_sources(folder, sources):
        folder.mkdir()
        files = []
        for name, source in sources.items():
            path = folder / (name + ".java")
            path.write_text(source)
            files.append(path)
        subprocess.run(["javac", "--release", "8", "-d", folder, *files], check=True)
        return {p.relative_to(folder).as_posix(): p.read_bytes() for p in folder.rglob("*.class")}

    original = compile_sources(base / "before", {
        "Parent": "package api; public class Parent {}",
        "Face": "package api; public interface Face {}",
        "Child": "package app; public class Child extends api.Parent {" + main + "}",
        "Impl": "package app; public class Impl implements api.Face {" + main + "}",
        "Local": "package api; public class Local extends Parent implements Face {" + main + "}",
        "Cycle": "package api; public interface Cycle extends Face {}",
    })
    updated = compile_sources(base / "after", {
        "Parent": "package api; class Parent {}",
        "Face": "package api; interface Face {}",
        "Other": "package api; public class Other {}",
    })
    hidden = {**original, **updated}
    circular = compile_sources(base / "cycle", {
        "Cycle": "package api; public interface Cycle {}",
        "Face": "package api; public interface Face extends Cycle {}",
    })
    changed = compile_sources(base / "changed", {
        "Parent": "package api; public interface Parent {}",
        "Face": "package api; public class Face {}",
    })
    final_parent = compile_sources(base / "final", {
        "Parent": "package api; public final class Parent {}",
    })
    cases = [
        ("app.Child", original, None),
        ("app.Impl", original, None),
        ("api.Local", hidden, None),
        ("app.Fake", {**original, "app/Fake.class": original["app/Child.class"]},
         "NoClassDefFoundError"),
        ("app.Child", {**original, "api/Parent.class": updated["api/Other.class"]},
         "NoClassDefFoundError"),
        ("app.Child", hidden, "IllegalAccessError"),
        ("app.Impl", hidden, "IllegalAccessError"),
        ("app.Impl", {**original, "api/Face.class": circular["api/Face.class"]},
         "ClassCircularityError"),
        ("app.Child", {**original, **final_parent}, "IncompatibleClassChangeError"),
        ("app.Child", {**original, **changed}, "IncompatibleClassChangeError"),
        ("app.Impl", {**original, **changed}, "IncompatibleClassChangeError"),
    ]
    for entry, classes, error in cases:
        with ZipFile(work / "linkage.jar", "w") as jar:
            jar.writestr("META-INF/MANIFEST.MF", f"Manifest-Version: 1.0\nMain-Class: {entry}\n\n")
            for name, data in classes.items():
                jar.writestr(name, data)
        for cmd in (["java"], [binary, "-Xint"], [binary, "-Xjit"], [binary, "-Xjit-tiered"]):
            p = subprocess.run([*cmd, "-jar", "linkage.jar"], cwd=work,
                               timeout=timeout, capture_output=True)
            if error:
                ok = p.returncode == 1 and not p.stdout and ("java.lang." + error).encode() in p.stderr
            else:
                ok = p.returncode == 0 and p.stdout.strip() == b"main ran"
            if not ok or b"panicked" in p.stderr or b", class=)" in p.stderr:
                raise RuntimeError(f"LinkageProbe {entry} expected {error or 'success'}: {p!r}")
    print(f"LinkageProbe: {len(cases)} matched in 3 modes")
    return len(cases)


def compare_access(work, binary, timeout):
    # Keep the client's original symbolic references after an incompatible library update.
    source = ROOT / "tests/launcher/access"
    classes = work / "access"
    classes.mkdir()
    compiler = ["javac", "--release", "8", "-d", classes]
    subprocess.run([*compiler, source / "before/Library.java", source / "AccessProbe.java"], check=True)
    subprocess.run([*compiler, source / "after/Library.java"], check=True)
    (classes / "api/Library$Missing.class").unlink()
    subprocess.run(["jar", "cfe", work / "access.jar", "client.AccessProbe", "-C", classes, "."],
                   check=True)
    args = ["-jar", "access.jar"]
    expected = observe(work, ["java", *args], timeout)
    actual = observe(work, [binary, *args], timeout)
    if len(expected) != 55 or expected != actual:
        raise RuntimeError(f"AccessProbe: OpenJDK={expected!r}, Tomato={actual!r}")
    print(f"AccessProbe: {len(expected)} matched")
    return len(expected)


def compare_operands(work, binary, timeout):
    source = ROOT / "tests/launcher/OperandProbe.java"
    subprocess.run(["javac", "--release", "8", "-g:none", "-d", work, source], check=True)
    classes = {p.name: p.read_bytes() for p in work.glob("OperandProbe*.class")}
    original = classes["OperandProbe.class"]

    def replace(data, before, after):
        before, after = bytes.fromhex(before), bytes.fromhex(after)
        if len(before) != len(after) or data.count(before) != 1:
            raise RuntimeError(f"Ambiguous OperandProbe instruction: {before.hex()}")
        return data.replace(before, after)

    def check(label, main, error=None, **changes):
        with ZipFile(work / "operand.jar", "w") as jar:
            jar.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\nMain-Class: OperandProbe\n\n")
            entries = dict(classes)
            entries["OperandProbe.class"] = main
            for inner, data in changes.items():
                entries[f"OperandProbe${inner}.class"] = data
            for name, contents in entries.items():
                jar.writestr(name, contents)
        outputs = []
        for exe in ("java", binary):
            result = subprocess.run([exe, "-jar", "operand.jar"], cwd=work,
                                    timeout=timeout, capture_output=True)
            if error is not None:
                if (result.returncode != 1 or result.stdout or error not in result.stderr
                        or b"panicked" in result.stderr):
                    raise RuntimeError(f"OperandProbe {label}: {result!r}")
            elif result.returncode or not result.stdout:
                raise RuntimeError(f"OperandProbe {label}: {result!r}")
            outputs.append(result.stdout.splitlines())
        if outputs[0] != outputs[1]:
            raise RuntimeError(f"OperandProbe {label}: OpenJDK={outputs[0]}, Tomato={outputs[1]}")

    # Feed raw ints to boolean stores and ireturn. Remove javac's explicit i2b/i2s/i2c.
    narrow = original
    for before, after in [("0454", "0554"), ("04ac", "05ac"), ("04b5", "05b5"),
                          ("04b3", "05b3"), ("91b5", "00b5"), ("93b3", "00b3"),
                          ("92b3", "00b3"), ("91ac", "00ac"), ("93ac", "00ac"),
                          ("92ac", "00ac")]:
        narrow = replace(narrow, before, after)
    check("valid wide arguments", original)
    check("narrowing", narrow)

    # Each invalid mutation runs in a separate process, before any output.
    invalid = [
        ("void return in boolean method", "04ac", "00b1"),
        ("wrong reference return type", "01b0", "2ab0"),
        ("float return in boolean method", "04ac", "0bae"),
        ("wrong field receiver", "2b04b5", "2c04b5"),
        ("wrong reference field type", "2b01b5", "2b2bb5"),
        ("wrong reference argument", "01b8", "2bb8"),
        ("float in boolean field", "04b5", "0bb5"),
        ("float in static boolean", "04b3", "0bb3"),
        ("wrong argument for identity", "08b8", "0bb8"),
        ("wrong interface argument", "0a0f05bc0b", "0f0f05bc0b"),
        ("wrong interface count", "06003605", "05003605"),
        ("nonzero reserved byte", "06003605", "06013605"),
    ]
    for label, before, after in invalid:
        check(label, replace(original, before, after), b"java.lang.VerifyError")

    # A matching method alone does not make Impl an implementation of Call.
    impl = classes["OperandProbe$Impl.class"].replace(b"OperandProbe$Call", b"OperandProbe$Mock")
    check("unrelated interface", original, b"java.lang.IncompatibleClassChangeError", Impl=impl)
    missing = classes["OperandProbe$Call.class"].replace(b"apply", b"other")
    check("missing declaration", original, b"java.lang.NoSuchMethodError", Call=missing)
    missing = classes["OperandProbe$Impl.class"].replace(b"apply", b"other")
    check("missing implementation", original, b"java.lang.AbstractMethodError", Impl=missing)
    count = len(invalid) + 5
    print(f"OperandProbe: {count} matched")
    return count


def compare_streams(work, binary, timeout):
    def read(command):
        result = subprocess.run(command, cwd=work, input="你好🍅\n".encode(),
                                capture_output=True, timeout=timeout, check=True)
        # No launcher banners or implicit test reports may leak into Java output.
        return result.stdout.splitlines(), result.stderr.splitlines()

    expected = read(["java", "-Dfile.encoding=UTF-8", "-cp", "tomato-tests.jar",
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

    expected = trace(["java", "-cp", "tomato-tests.jar", "tomato.test.UncaughtProbe"])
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
        launch = compare_main(work, binary, args.timeout)
        jar = compare_jar(work, binary, args.timeout)
        invalid = compare_invalid_bytecode(work, binary, args.timeout)
        verifier = compare_verifier(work, binary, args.timeout)
        linkage = compare_linkage(work, binary, args.timeout)
        access = compare_access(work, binary, args.timeout)
        operands = compare_operands(work, binary, args.timeout)
        streams = compare_streams(work, binary, args.timeout)
        uncaught = compare_uncaught(work, binary, args.timeout)
        total = (sum(suites.values()) + streams + uncaught + launch + jar + invalid
                 + verifier + linkage + access + operands)
        print(f"Total: {total} matched")


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, subprocess.SubprocessError, OSError) as error:
        sys.exit(str(error))
