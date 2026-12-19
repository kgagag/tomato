"""Run Spring Boot 2.7 on OpenJDK and Tomato, using a separate HTTP client."""
import argparse
from http.client import HTTPConnection
import os
from pathlib import Path
import subprocess
import tempfile
import threading
from zipfile import ZipFile, ZIP_DEFLATED

from run import HERE, ROOT, dependency

JARS = [
    "org.springframework.boot:spring-boot:2.7.18",
    "org.springframework.boot:spring-boot-autoconfigure:2.7.18",
    "jakarta.annotation:jakarta.annotation-api:1.3.5",
    *["org.springframework:spring-" + part + ":5.3.39"
      for part in ("core", "beans", "context", "aop", "jcl", "expression", "web", "webmvc")],
    *["org.apache.tomcat.embed:tomcat-embed-" + part + ":9.0.83"
      for part in ("core", "el", "websocket")],
]


def build(work, jars):
    classes = work / "classes"
    classes.mkdir()
    subprocess.run(["javac", "--release", "8", "-proc:none", "-encoding", "UTF-8",
                    "-cp", os.pathsep.join(map(str, jars)), "-d", classes, HERE / "BootChecks.java"],
                   check=True)
    jar = work / "boot.jar"
    with ZipFile(jar, "w", ZIP_DEFLATED) as out:
        out.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nMain-Class: tomato.boot.BootChecks\r\n\r\n")
        out.writestr("application.properties", "server.address=127.0.0.1\nserver.port=0\n")
        for file in classes.rglob("*"):
            out.write(file, file.relative_to(classes).as_posix())
        # Boot 与 autoconfigure 会给同一个扩展点各自注册实现，不能覆盖前一个 JAR。
        factories = {}
        for path in jars:
            with ZipFile(path) as lib:
                for name in lib.namelist():
                    if name == "META-INF/spring.factories":
                        text = lib.read(name).decode().replace("\\\n", "")
                        for line in text.splitlines():
                            if not line.startswith("#") and "=" in line:
                                key, value = line.split("=", 1)
                                factories.setdefault(key, []).append(value)
                    elif name not in out.NameToInfo and not name.startswith("META-INF/versions/"):
                        out.writestr(name, lib.read(name))
        out.writestr("META-INF/spring.factories",
                     "".join(k + "=" + ",".join(v) + "\n" for k, v in factories.items()))
    return jar


def test(vm, jar):
    print(Path(vm).name, flush=True)
    with subprocess.Popen([vm, "-Xmx128m", "-jar", jar], cwd=ROOT, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True) as proc:
        timeout = threading.Timer(90, proc.kill)
        timeout.start()
        try:
            log = []
            for line in proc.stdout:
                log.append(line)
                if line.startswith("PORT="):
                    port = int(line[5:])
                    break
            else:
                raise RuntimeError("Startup failed\n" + "".join(log))
            for names in (("Tomato", "Spring"), ("Again",)):
                client = HTTPConnection("127.0.0.1", port, timeout=15)
                try:
                    for name in names:
                        client.request("GET", "/hello?name=" + name)
                        response = client.getresponse()
                        body = response.read().decode()
                        if response.status != 200 or body != "Hello " + name:
                            raise RuntimeError(f"HTTP {response.status}: {body[:200]}")
                        print("tomato/test/BootHttp" + name + " passed", flush=True)
                finally:
                    client.close()
            proc.stdin.write("\n")
            proc.stdin.flush()
            log.extend(proc.stdout)
            if proc.wait() or "tomato/test/BootClose passed\n" not in log or any(
                    "Exception in thread" in line or "UnsatisfiedLinkError" in line for line in log):
                raise RuntimeError("Server failed\n" + "".join(log))
            print("tomato/test/BootClose passed")
        finally:
            timeout.cancel()
            if proc.poll() is None:
                proc.kill()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=ROOT / "target/release/tomato")
    parser.add_argument("--download", action="store_true")
    args = parser.parse_args()
    binary = args.tomato.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="tomato-boot-") as folder:
        jar = build(Path(folder), [dependency(j, args.download) for j in JARS])
        test("java", jar)
        test(binary, jar)


if __name__ == "__main__":
    main()
