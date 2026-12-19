#!/usr/bin/env python3
"""Compile Java 8 probes and compare independent OpenJDK and Tomato runs."""

import argparse
from contextlib import contextmanager, nullcontext
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import threading
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
CACHE = ROOT / "target/framework-jars"
LOGS = ROOT / "target/framework-results"
HUTOOL = "cn.hutool:hutool-all:5.8.38"
CODEC = "commons-codec:commons-codec:1.16.0"
IO = "commons-io:commons-io:2.15.0"
OKIO = "com.squareup.okio:okio:1.17.5"

# Each group has its own classpath. In particular, providers in the crypto
# group must not change how an HTTP client initializes.
GROUPS = {
    "Json": (["GsonJson", "Jackson", "JacksonStream", "Fastjson2", "HutoolJson"], [
        "com.google.code.gson:gson:2.9.0", "com.alibaba.fastjson2:fastjson2:2.0.53", HUTOOL,
        "com.fasterxml.jackson.core:jackson-core:2.17.2",
        "com.fasterxml.jackson.core:jackson-annotations:2.17.2",
        "com.fasterxml.jackson.core:jackson-databind:2.17.2"]),
    "File": (["CommonsFile", "CommonsStream", "CommonsPath", "HutoolFile", "OkioFile"], [
        IO, HUTOOL, OKIO]),
    "Crypto": (["BouncyAES", "JceAES", "HutoolAES", "BouncySHA256", "CodecSHA256"], [
        "org.bouncycastle:bcprov-jdk18on:1.80", CODEC, HUTOOL]),
    "Excel": (["PoiXls", "PoiXlsx", "PoiAddress", "JExcel", "HutoolExcel"], [
        "org.apache.poi:poi:5.2.5", "org.apache.poi:poi-ooxml:5.2.5",
        "org.apache.poi:poi-ooxml-lite:5.2.5", "org.apache.xmlbeans:xmlbeans:5.2.0",
        "org.apache.commons:commons-compress:1.25.0", "com.github.virtuald:curvesapi:1.08",
        "org.apache.commons:commons-collections4:4.4", "org.apache.commons:commons-math3:3.6.1",
        "com.zaxxer:SparseBitSet:1.3", "org.apache.logging.log4j:log4j-api:2.21.1",
        "net.sourceforge.jexcelapi:jxl:2.6.12", CODEC, IO, HUTOOL]),
    "Net": (["ApacheHttp", "HttpCore", "OkHttp", "HutoolHttp", "OkioHttp"], [
        "org.apache.httpcomponents:httpclient:4.5.13", "org.apache.httpcomponents:httpcore:4.4.13",
        "commons-logging:commons-logging:1.2", "com.squareup.okhttp3:okhttp:3.14.9",
        OKIO, CODEC, HUTOOL]),
}


def dependency(coordinate, download):
    group, artifact, version = coordinate.split(":")
    name = f"{artifact}-{version}.jar"
    relative = f"{group.replace('.', '/')}/{artifact}/{version}/{name}"
    cached = CACHE / name
    for path in (cached, Path.home() / ".m2/repository" / relative):
        if path.is_file():
            return path
    if not download:
        raise SystemExit(f"Missing {name}. Supply it in {CACHE} or use --download.")
    CACHE.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=CACHE) as folder:
        temp = Path(folder) / name
        subprocess.run(["curl", "-fsS", "--max-time", "90", "-o", str(temp),
                        "https://repo.maven.apache.org/maven2/" + relative], check=True)
        with ZipFile(temp) as jar:
            if jar.testzip():
                raise SystemExit(f"Invalid JAR: {name}")
        temp.replace(cached)
    return cached


def compile_group(work, group, jars):
    classes = work / "classes"
    classes.mkdir()
    subprocess.run(["javac", "-encoding", "UTF-8", "-proc:none", "--release", "8",
                    "-cp", os.pathsep.join(map(str, jars)), "-d", str(classes),
                    str(HERE / (group + "Checks.java"))], check=True)
    runtime = work / "tomato-tests.jar"
    shutil.copyfile(ROOT / "bin/tomato-tests.jar", runtime)
    with ZipFile(runtime, "a") as out:
        for path in classes.rglob("*.class"):
            out.write(path, path.relative_to(classes).as_posix())
        # poi and poi-ooxml contribute different providers under the same path.
        services = {}
        for lib in jars:
            with ZipFile(lib) as jar:
                for entry in jar.infolist():
                    name = entry.filename
                    if entry.is_dir() or name == "module-info.class" or name in out.NameToInfo:
                        continue
                    if name.startswith("META-INF/services/"):
                        services.setdefault(name, []).append(jar.read(entry))
                        continue
                    if name.startswith("META-INF/"):
                        continue
                    out.writestr(name, jar.read(entry))
        for name, entries in services.items():
            out.writestr(name, b"\n".join(entries))


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path != "/tomato":
            self.send_error(404)
            return
        body = "番茄 HTTP".encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/plain; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


@contextmanager
def loopback():
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server.server_port
        finally:
            server.shutdown()
            thread.join()


def run(work, group, case, vm, binary, port, timeout):
    name = f"tomato.test.{group}Checks${case}"
    command = (["java", "-Dfile.encoding=UTF-8", "-cp", "tomato-tests.jar", name] if vm == "java"
               else [binary, "-Xmx128m", name.replace(".", "/")])
    with tempfile.TemporaryDirectory(dir=work) as folder:
        cwd = Path(folder)
        for jar in [work / "tomato-tests.jar", work.parent / "rt.jar"]:
            try:
                os.link(jar, cwd / jar.name)
            except OSError:
                shutil.copyfile(jar, cwd / jar.name)
        if vm == "tomato":
            (cwd / "lib").mkdir()
            lib = ROOT / "bin/lib"
            for data in ("tzdb.dat", "currency.data"):
                shutil.copyfile(lib / data, cwd / "lib" / data)
            if (lib / "jce.jar").is_file():
                for name in ("jce.jar", "ext/sunjce_provider.jar", "security/java.security"):
                    (cwd / "lib" / name).parent.mkdir(exist_ok=True)
                    shutil.copyfile(lib / name, cwd / "lib" / name)
                shutil.copytree(lib / "security/policy", cwd / "lib/security/policy")
            for name in ("charsets.jar", "ext/bcprov.jar"):
                if (lib / name).is_file():
                    shutil.copyfile(lib / name, cwd / "lib" / name)
            if (lib / "rt.jar").is_file():
                for name in ("rt.jar", "jsse.jar", "resources.jar", "security/cacerts"):
                    try:
                        os.link(lib / name, cwd / "lib" / name)
                    except OSError:
                        shutil.copyfile(lib / name, cwd / "lib" / name)
        if port:
            (cwd / "port.bin").write_bytes(port.to_bytes(2, "big"))
        try:
            p = subprocess.run(command, cwd=cwd, capture_output=True, timeout=timeout)
            output = p.stdout.decode("utf-8", errors="replace")
            errors = p.stderr.decode("utf-8", errors="replace")
            status = p.returncode
            if status == 0 and vm == "tomato" and group == "Excel" and case != "PoiAddress":
                sheet = "sheet1" if case == "HutoolExcel" else "data"
                verify = subprocess.run(["java", "-Dfile.encoding=UTF-8", "-cp", "tomato-tests.jar",
                                         "tomato.test.ExcelChecks$Verify", sheet],
                                        cwd=cwd, capture_output=True, timeout=timeout)
                if verify.returncode or verify.stdout.splitlines() != p.stdout.splitlines():
                    status = 1
                    errors = "OpenJDK failed to verify workbook\n" + verify.stderr.decode("utf-8", "replace")
        except subprocess.TimeoutExpired:
            status, output, errors = -1, "", "timeout"
        (LOGS / f"{case}.{vm}.log").write_text(
            f"exit={status}\nstdout\n{output}\nstderr\n{errors}\n", encoding="utf-8")
        if status or not output.strip():
            return None, errors.strip().splitlines() or [f"exit={status}, no result"]
        return output.splitlines(), []


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--group", nargs="+", choices=GROUPS, default=list(GROUPS))
    parser.add_argument("--download", action="store_true", help="fetch missing JARs from Maven Central")
    parser.add_argument("--tomato", type=Path, default=ROOT / "bin/tomato")
    parser.add_argument("--timeout", type=int, help="timeout per process in seconds")
    args = parser.parse_args()
    binary = args.tomato.resolve(strict=True)
    for data in ("tzdb.dat", "currency.data"):
        if not (ROOT / "bin/lib" / data).is_file():
            raise SystemExit(f"Missing bin/lib/{data}. Rebuild with build.sh or build.bat.")
    LOGS.mkdir(parents=True, exist_ok=True)
    counts = {"PASS": 0, "FAIL": 0, "BASELINE": 0}
    with tempfile.TemporaryDirectory(prefix="tomato-frameworks-") as folder:
        root = Path(folder)
        shutil.copyfile(ROOT / "bin/rt.jar", root / "rt.jar")
        for group in dict.fromkeys(args.group):
            cases, coords = GROUPS[group]
            # XMLBeans startup can take more than 30 seconds on a debug build.
            timeout = args.timeout if args.timeout is not None else (120 if group == "Excel" else 30)
            work = root / group
            work.mkdir()
            compile_group(work, group, [dependency(c, args.download) for c in coords])
            with (loopback() if group == "Net" else nullcontext()) as port:
                for case in cases:
                    expected, errors = run(work, group, case, "java", binary, port, timeout)
                    if expected is None:
                        result = "BASELINE"
                    else:
                        actual, errors = run(work, group, case, "tomato", binary, port, timeout)
                        result = "PASS" if expected == actual else "FAIL"
                        if not errors and result == "FAIL":
                            errors = [f"expected {expected}, got {actual}"]
                    counts[result] += 1
                    detail = next((e for e in reversed(errors) if e.startswith("Caused by:")),
                                  errors[0] if errors else "")
                    print(f"{result:8} {group}/{case} {detail[:210]}", flush=True)
    print(counts)
    return 1 if counts["FAIL"] or counts["BASELINE"] else 0


if __name__ == "__main__":
    raise SystemExit(main())
