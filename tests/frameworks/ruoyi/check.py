"""Smoke test the local Tomato captcha endpoint without solving or submitting a challenge."""
import argparse
from http.client import HTTPConnection
from http.cookies import SimpleCookie
import struct
import zlib


def check_png(data):
    assert data.startswith(b"\x89PNG\r\n\x1a\n")
    pos = 8
    for expected in (b"IHDR", b"IDAT", b"IEND"):
        size, kind = struct.unpack_from(">I4s", data, pos)
        assert kind == expected
        pos += 8
        chunk = data[pos:pos + size]
        pos += size
        assert struct.unpack_from(">I", data, pos)[0] == zlib.crc32(kind + chunk)
        pos += 4
        if kind == b"IHDR":
            assert struct.unpack(">IIBBBBB", chunk) == (160, 60, 8, 0, 0, 0, 0)
        if kind == b"IDAT":
            pixels = zlib.decompress(chunk)
            assert len(pixels) == 161 * 60 and not any(pixels[::161])
            assert sum(value < 100 for value in pixels) > 200
    assert pos == len(data)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=8089)
    args = parser.parse_args()
    cookies = SimpleCookie()
    seen = set()
    for n, kind in enumerate(("math", "math", "char")):
        conn = HTTPConnection("127.0.0.1", args.port, timeout=420)
        try:
            headers = {"Cookie": "; ".join(c.OutputString(attrs=[]) for c in cookies.values())}
            conn.request("GET", f"/captcha/captchaImage?type={kind}&s={n}", headers=headers)
            response = conn.getresponse()
            data = response.read()
            assert response.status == 200 and response.getheader("Content-Type") == "image/png"
            assert "no-store" in response.getheader("Cache-Control", "")
            for key, value in response.getheaders():
                if key.lower() == "set-cookie":
                    cookies.load(value)
            assert "JSESSIONID" in cookies
            check_png(data)
            assert data not in seen
            seen.add(data)
            print(f"captcha/{kind} {n + 1} passed")
        finally:
            conn.close()


if __name__ == "__main__":
    main()
