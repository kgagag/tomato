"""Run the same Java 8 Unsafe bytecode on OpenJDK and Tomato. No downloads."""

import argparse
from pathlib import Path
import re
import subprocess
import tempfile
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "tests/unsafe"
RT = ROOT / "jre/lib/rt.jar"


def build(work, entry, sources, library=None):
    classes = work / entry
    classes.mkdir(exist_ok=True)
    subprocess.run(["javac", "-proc:none", "-encoding", "UTF-8", "-source", "8", "-target", "8",
                    "-bootclasspath", RT, "-cp", library or classes, "-d", classes,
                    *[SOURCE / name for name in sources]], check=True)
    jar = work / (entry + ".jar")
    with ZipFile(jar, "w") as out:
        out.writestr("META-INF/MANIFEST.MF", f"Manifest-Version: 1.0\r\nMain-Class: {entry}\r\n\r\n")
        for path in classes.glob("*.class"):
            if path.name != "DefinedByUnsafe.class":
                out.write(path, path.name)
        if library:
            with ZipFile(library) as lib:
                for name in lib.namelist():
                    if name.startswith("com/") and not name.endswith("/"):
                        out.writestr(name, lib.read(name))
    return jar


def fastjson(work, path):
    # A standalone fastjson2 JAR or the dependency in an existing Spring Boot JAR.
    with ZipFile(path) as app:
        if "com/alibaba/fastjson2/JSON.class" in app.namelist():
            return path
        libs = [n for n in app.namelist() if re.fullmatch(r"BOOT-INF/lib/fastjson2-\d[^/]*\.jar", n)]
        if len(libs) != 1:
            raise SystemExit(f"Expected one fastjson2 JAR in {path}, found {libs}")
        lib = work / Path(libs[0]).name
        lib.write_bytes(app.read(libs[0]))
        return lib


def run(command):
    p = subprocess.run(command, cwd=ROOT, capture_output=True, timeout=45, encoding="utf-8")
    if p.returncode or not p.stdout.strip():
        raise SystemExit(f"{command} exited {p.returncode}\n{p.stdout}\n{p.stderr}")
    return p.stdout.splitlines()


def compare(binary, jar, label, java8_only=False):
    args = ["-Xmx64m", "-jar", jar]
    expected = run(["java", "-Dfile.encoding=UTF-8", *args])
    for mode in ("-Xint", "-Xjit", "-Xjit-tiered"):
        flags = [binary, mode]
        if java8_only and mode != "-Xint":
            flags.append("-Xjit-threshold=3")
        actual = run([*flags, *args])
        if actual != expected:
            raise SystemExit(f"{label} {mode} expected {expected}, got {actual}")
        if java8_only:
            defined = jar.with_suffix("") / "DefinedByUnsafe.class"
            if run([*flags, *args, defined]) != ["monitors passed", "defineClass passed"]:
                raise SystemExit(f"Java 8 checks failed in {mode}")
        print(f"PASS {label} {mode}", flush=True)
    return expected


def atomic_access(binary, work):
    jar = build(work, "AtomicAccessProbe", ["AtomicAccessProbe.java", "UnsafeProbe.java", "MonitorProbe.java"])
    expected = compare(binary, jar, "Atomic access")
    for gc in ("full", "concurrent"):
        flags = [binary, "-Xjit-tiered", "-Xjit-sync", "-Xjit-threshold=3", "-verbose:jit",
                 "-Xgc:" + gc, "-Xmx8m", "-jar", jar]
        p = subprocess.run(flags, cwd=ROOT, capture_output=True, timeout=45, encoding="utf-8")
        if p.returncode or p.stdout.splitlines() != expected:
            raise SystemExit(f"Atomic access {gc} failed\n{p.stdout}\n{p.stderr}")
        for method in ("cycle", "count", "read", "root", "buckets"):
            if f"promoted AtomicAccessProbe.{method}(" not in p.stderr:
                raise SystemExit(f"Atomic access {gc} did not promote {method}")
        print(f"PASS Atomic access optimized -Xgc:{gc}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=ROOT / "bin/tomato")
    parser.add_argument("--fastjson-only", action="store_true", help="skip the separate Unsafe probe")
    parser.add_argument("--fastjson", type=Path, action="append", default=[],
                        help="Fastjson2 or Spring Boot JAR. Repeat to check multiple versions.")
    args = parser.parse_args()
    if args.fastjson_only and not args.fastjson:
        parser.error("--fastjson-only requires --fastjson")
    binary = args.tomato.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="tomato-unsafe-") as folder:
        work = Path(folder)
        if not args.fastjson_only:
            jar = build(work, "UnsafeProbe", ["UnsafeProbe.java", "MonitorProbe.java"])
            compare(binary, jar, "Unsafe + Java 8 monitors and defineClass", java8_only=True)
            atomic_access(binary, work)
        for path in args.fastjson:
            lib = fastjson(work, path)
            jar = build(work, "FastjsonProbe", ["FastjsonProbe.java"], lib)
            compare(binary, jar, lib.name)


if __name__ == "__main__":
    main()
