"""Compare Jedis on OpenJDK and Tomato against a disposable loopback Redis."""
import argparse
from contextlib import contextmanager
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import time

from run import ROOT, compile_group, dependency

SLF4J = ["org.slf4j:slf4j-api:1.7.36", "org.slf4j:slf4j-nop:1.7.36"]
JARS = ["redis.clients:jedis:3.9.0", "org.apache.commons:commons-pool2:2.11.1", *SLF4J]


@contextmanager
def server(work):
    if not shutil.which("redis-server"):
        raise SystemExit("Install redis-server before running this test.")
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = str(sock.getsockname()[1])
    log = work / "redis.log"
    # Only proceed after our own process has successfully bound the requested port.
    proc = subprocess.Popen(["redis-server", "--bind", "127.0.0.1", "--port", port,
                             "--save", "", "--appendonly", "no", "--dir", str(work),
                             "--logfile", str(log)], cwd=work)
    try:
        for _ in range(100):
            if proc.poll() is not None:
                raise RuntimeError(log.read_text() if log.exists() else "Redis failed to start")
            if log.exists() and "Ready to accept connections" in log.read_text():
                yield port
                return
            time.sleep(0.05)
        raise RuntimeError("Redis startup timed out")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=ROOT / "target/release/tomato")
    parser.add_argument("--download", action="store_true")
    args = parser.parse_args()
    binary = args.tomato.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="tomato-redis-") as folder:
        work = Path(folder)
        compile_group(work, "Redis", [dependency(j, args.download) for j in JARS])
        jar = work / "tomato-tests.jar"
        subprocess.run(["jar", "ufe", jar, "tomato.test.RedisChecks"], check=True)
        with server(work) as port:
            def run(vm, mode):
                result = subprocess.run([vm, "-Xmx64m", "-jar", jar, port, mode], cwd=ROOT,
                                        stdout=subprocess.PIPE, text=True, timeout=90, check=True)
                return result.stdout.splitlines()

            expected = run("java", "java")
            actual = run(binary, "tomato")
            expected += run("java", "verify")
            if len(expected) != 16 or len(set(expected)) != 16 or expected != actual:
                raise SystemExit(f"OpenJDK: {expected}\nTomato: {actual}")
            print(*actual, sep="\n")
            print(f"{len(actual)} checks matched")


if __name__ == "__main__":
    main()
