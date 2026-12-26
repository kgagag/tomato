"""Run Spring Boot 2.7 on OpenJDK and Tomato, using a separate HTTP client."""
import argparse
from contextlib import closing, contextmanager
from http.client import HTTPConnection
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time
from zipfile import ZipFile, ZIP_DEFLATED, ZIP_STORED

import redis_check
from redis_netty import LETTUCE
from run import HERE, ROOT, dependency

JARS = [
    "org.springframework.boot:spring-boot:2.7.18",
    "org.springframework.boot:spring-boot-autoconfigure:2.7.18",
    *["com.fasterxml.jackson.core:jackson-" + part + ":2.17.2"
      for part in ("annotations", "core", "databind")],
    "jakarta.annotation:jakarta.annotation-api:1.3.5",
    *["org.springframework:spring-" + part + ":5.3.39"
      for part in ("core", "beans", "context", "aop", "jcl", "expression", "web", "webmvc")],
    *["org.apache.tomcat.embed:tomcat-embed-" + part + ":9.0.83"
      for part in ("core", "el", "websocket")],
]


REDIS_JARS = [
    *["org.springframework.data:spring-data-" + part + ":2.7.18"
      for part in ("commons", "keyvalue", "redis")],
    *["org.springframework:spring-" + part + ":5.3.39"
      for part in ("context-support", "tx", "oxm")],
]


def build(work, jars, redis=False, loader=None):
    sources = [HERE / "BootChecks.java", HERE / "OrderController.java"]
    if redis:
        sources.append(HERE / "RedisOrderStore.java")
    classes = work / "classes"
    classes.mkdir()
    subprocess.run(["javac", "--release", "8", "-proc:none", "-encoding", "UTF-8",
                    "-cp", os.pathsep.join(map(str, jars)), "-d", classes, *sources],
                   check=True)
    jar = work / "boot.jar"
    with ZipFile(jar, "w", ZIP_DEFLATED) as out:
        prefix = "BOOT-INF/classes/" if loader else ""
        main = "tomato.boot.BootChecks"
        if loader:
            main = "org.springframework.boot.loader.JarLauncher\r\nStart-Class: " + main
        out.writestr("META-INF/MANIFEST.MF", f"Manifest-Version: 1.0\r\nMain-Class: {main}\r\n\r\n")
        out.writestr(prefix + "application.properties", "server.address=127.0.0.1\nserver.port=0\n")
        for file in classes.rglob("*"):
            out.write(file, prefix + file.relative_to(classes).as_posix())
        if loader:
            with ZipFile(loader) as lib:
                for name in lib.namelist():
                    if name.startswith("org/"):
                        out.writestr(name, lib.read(name))
            out.writestr(prefix, b"")
            for path in jars:
                out.write(path, "BOOT-INF/lib/" + path.name, compress_type=ZIP_STORED)
            return jar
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


@contextmanager
def application(vm, jar, redis_port=None, client="jedis", tiered=False):
    name = "java" if vm == "java" else "tomato"
    print(name, flush=True)
    args = [vm, *(["-Xjit-tiered"] if tiered else []), "-Xmx128m", "-jar", jar]
    if redis_port:
        args.extend(["--spring.profiles.active=redis", "--spring.cache.type=redis",
                     "--spring.redis.url=redis://127.0.0.1:" + redis_port,
                     "--spring.redis.client-type=" + client])
    log = jar.parent / (name + ".log")
    with log.open("w") as output, subprocess.Popen(
            args, cwd=ROOT, stdin=subprocess.PIPE, stdout=output, stderr=subprocess.STDOUT) as proc:
        try:
            deadline = time.monotonic() + 90
            while proc.poll() is None and time.monotonic() < deadline:
                match = re.search(rb"^PORT=(\d+)\r?\n", log.read_bytes(), re.MULTILINE)
                if match:
                    break
                time.sleep(0.1)
            else:
                raise RuntimeError("Startup failed or timed out")
            yield int(match.group(1))
            proc.communicate(input=b"\n", timeout=30)
            text = log.read_text()
            if proc.returncode or "tomato/test/BootClose passed" not in text or any(
                    error in text for error in ("Exception in thread", "UnsatisfiedLinkError",
                                                "panicked at", "Tomato fatal error")):
                raise RuntimeError("Server failed")
            if redis_port:
                print(name)
            print("tomato/test/BootClose passed", flush=True)
        except Exception:
            print(log.read_text()[-6000:], flush=True)
            raise
        finally:
            if proc.poll() is None:
                proc.kill()


def check(client, name, method, path, status, expected, data=None):
    headers = {}
    if data is not None:
        headers["Content-Type"] = "application/json"
        if not isinstance(data, str):
            data = json.dumps(data, ensure_ascii=False)
        data = data.encode("utf-8")
    client.request(method, path, data, headers)
    response = client.getresponse()
    body = response.read().decode()
    if response.status != status:
        raise RuntimeError(f"{name}: expected {status}, got HTTP {response.status}: {body[:200]}")
    if isinstance(expected, dict):
        if response.headers.get_content_type() != "application/json":
            raise RuntimeError(f"{name}: expected JSON, got {response.getheader('Content-Type')}")
        body = json.loads(body)
    if body != expected:
        raise RuntimeError(f"{name}: expected {expected!r}, got {body!r}")
    print("tomato/test/Boot" + name + " passed", flush=True)


def test(port, order_id=1):
    with closing(HTTPConnection("127.0.0.1", port, timeout=15)) as client:
        for name in ("Tomato", "Spring"):
            check(client, "Http" + name, "GET", "/hello?name=" + name, 200, "Hello " + name)
        client.close()
        check(client, "HttpAgain", "GET", "/hello?name=Again", 200, "Hello Again")
        invalid = {"error": "invalid order"}
        check(client, "BadJson", "POST", "/orders", 400, invalid, '{"product":')
        check(client, "BadQuantity", "POST", "/orders", 400, invalid, {"product": "Tea", "quantity": 0})
        item = {"product": "番茄🍅", "quantity": 3}
        order = dict(item, id=order_id)
        path = "/orders/" + str(order_id)
        check(client, "Create", "POST", "/orders", 201, order, item)
        check(client, "Find", "GET", path, 200, order)
        check(client, "FindAgain", "GET", path, 200, order)
        check(client, "CacheHit", "GET", "/orders/reads", 200, {"reads": 1})
        check(client, "Delete", "DELETE", path, 204, "")
        check(client, "Missing", "GET", path, 404, {"error": "order not found"})
        check(client, "CacheEvict", "GET", "/orders/reads", 200, {"reads": 2})


def exchange(java_port, tomato_port):
    with closing(HTTPConnection("127.0.0.1", java_port, timeout=15)) as java, \
            closing(HTTPConnection("127.0.0.1", tomato_port, timeout=15)) as tomato:
        pairs = [(java, tomato, "JavaToTomato", 3), (tomato, java, "TomatoToJava", 4)]
        for writer, reader, label, order_id in pairs:
            item = {"product": label + " 番茄", "quantity": 42}
            order = dict(item, id=order_id)
            path = "/orders/" + str(order_id)
            check(writer, label + "Write", "POST", "/orders", 201, order, item)
            check(reader, label + "Read", "GET", path, 200, order)
            check(writer, label + "Cached", "GET", path, 200, order)

        # Each service started with two reads. Only the other VM's order was a cache miss.
        for writer, _, label, _ in pairs:
            check(writer, label + "CacheHit", "GET", "/orders/reads", 200, {"reads": 3})
        for writer, reader, label, order_id in pairs:
            path = "/orders/" + str(order_id)
            check(writer, label + "Delete", "DELETE", path, 204, "")
            check(reader, label + "Evict", "GET", path, 404, {"error": "order not found"})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=ROOT / "target/release/tomato")
    parser.add_argument("--download", action="store_true")
    clients = parser.add_mutually_exclusive_group()
    clients.add_argument("--redis", dest="client", action="store_const", const="jedis",
                         help="Test Spring Data with Jedis against a temporary Redis")
    clients.add_argument("--lettuce", dest="client", action="store_const", const="lettuce",
                         help="Test Spring Data with Lettuce against a temporary Redis")
    parser.add_argument("--nested", action="store_true", help="Run a Spring Boot 2 JarLauncher archive")
    parser.add_argument("--cold-starts", type=int, metavar="N",
                        help="Run the Web checks in N fresh tiered Tomato processes after OpenJDK")
    args = parser.parse_args()
    if args.cold_starts is not None and (args.cold_starts < 1 or args.client):
        parser.error("--cold-starts needs a positive count and the standalone Web sample")
    binary = args.tomato.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="tomato-boot-") as folder:
        work = Path(folder)
        jars = JARS.copy()
        if args.client:
            jars += REDIS_JARS
            jars += redis_check.JARS if args.client == "jedis" else LETTUCE + redis_check.SLF4J
        loader = dependency("org.springframework.boot:spring-boot-loader:2.7.18", args.download) if args.nested else None
        jar = build(work, [dependency(j, args.download) for j in jars], bool(args.client), loader)
        if args.client:
            with redis_check.server(work) as port, application("java", jar, port, args.client) as java:
                test(java)
                with application(binary, jar, port, args.client) as tomato:
                    test(tomato, 2)
                    exchange(java, tomato)
        else:
            with application("java", jar) as port:
                test(port)
            for run in range(1, (args.cold_starts or 1) + 1):
                start = time.monotonic()
                with application(binary, jar, tiered=bool(args.cold_starts)) as port:
                    ready = time.monotonic() - start
                    test(port)
                if args.cold_starts:
                    print(f"Cold start {run}/{args.cold_starts} passed, port ready in {ready:.3f}s", flush=True)


if __name__ == "__main__":
    main()
