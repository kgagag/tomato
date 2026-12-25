"""Measure a fresh local RuoYi process through its login form, first CAPTCHA and refresh."""
import argparse
import os
import socket
import subprocess
import tempfile
from http.client import HTTPConnection
from http.cookies import SimpleCookie
from pathlib import Path
from time import monotonic, sleep

from check import check_png

ROOT = Path(__file__).resolve().parents[3]


def login_page(host, port, mode, start, started):
    cookies = SimpleCookie()
    conn = HTTPConnection(host, port, timeout=420)

    def get(path):
        headers = {"User-Agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Chrome/121.0.0.0"}
        if cookies:
            headers["Cookie"] = "; ".join(c.OutputString(attrs=[]) for c in cookies.values())
        conn.request("GET", path, headers=headers)
        response = conn.getresponse()
        body = response.read()
        received = monotonic()
        if response.status != 200:
            raise RuntimeError(f"{path} returned HTTP {response.status}")
        for name, value in response.getheaders():
            if name.lower() == "set-cookie":
                cookies.load(value)
        return body, response, received

    try:
        body, _, form = get("/login")
        if "登录若依系统".encode() not in body or b'name="username"' not in body:
            raise RuntimeError("Missing login form")
        print(f"{mode}  startup={started-start:.3f}s  login={form-started:.3f}s", flush=True)
        previous = None
        for n in range(2):
            before = monotonic()
            body, response, received = get(f"/captcha/captchaImage?type=math&s={n}")
            check_png(body)
            if "JSESSIONID" not in cookies or "no-store" not in response.getheader("Cache-Control", ""):
                raise RuntimeError("Missing session or CAPTCHA cache policy")
            if n == 0:
                print(f"first_captcha={received-before:.3f}s  total={received-start:.3f}s", flush=True)
            else:
                if previous == body:
                    raise RuntimeError("CAPTCHA did not refresh")
                print(f"refresh={(received-before)*1000:.1f}ms", flush=True)
            previous = body
    finally:
        conn.close()


def measure(binary, jar, port, mode):
    host = "127.0.0.1"
    with socket.socket() as probe:
        probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        probe.bind((host, port))

    # Keep the extracted Boot dependencies private and remove them after termination.
    with tempfile.TemporaryDirectory() as tmp:
        log = Path(tmp) / "startup.log"
        command = [binary, "-" + mode, "-Xmx512m", "-jar", jar,
                   "--server.address=" + host, "--server.port=" + str(port)]
        with log.open("wb") as output, log.open("rb") as reader:
            start = monotonic()
            process = subprocess.Popen(command, cwd=ROOT, stdout=output, stderr=output,
                                       env=dict(os.environ, TMPDIR=tmp, TMP=tmp, TEMP=tmp))
            try:
                marker = "若依启动成功".encode()
                tail = b""
                while marker not in tail:
                    if process.poll() is not None:
                        raise RuntimeError(f"RuoYi exited with status {process.returncode}")
                    if monotonic() - start > 180:
                        raise TimeoutError("No RuoYi startup message after 180 seconds")
                    sleep(0.015)
                    tail = tail[-len(marker):] + reader.read()
                login_page(host, port, mode, start, monotonic())
            finally:
                process.terminate()
                try:
                    process.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=ROOT / "bin/tomato")
    parser.add_argument("--jar", type=Path, default=ROOT / "ruoyi-admin.jar")
    parser.add_argument("--port", type=int, default=8090)
    parser.add_argument("--mode", choices=["Xjit-startup", "Xjit", "Xjit-tiered", "Xint"], default="Xjit-startup")
    args = parser.parse_args()
    # Keep the symlink name because Tomato discovers the adjacent .jar.d directory.
    measure(args.tomato.resolve(strict=True), args.jar.absolute(), args.port, args.mode)
