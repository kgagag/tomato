"""Run the same HTTPS client on OpenJDK and Tomato with a temporary test certificate."""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import ssl
import subprocess
import tempfile
import threading

HERE = Path(__file__).resolve().parent
BIN = HERE.parents[1] / "bin"


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Length", "1")
        self.end_headers()
        self.wfile.write(b"A")


def prepare(work):
    # The private key and the client's trust store only exist in this test directory.
    (work / "cert.cnf").write_text(
        "[req]\ndistinguished_name=dn\nx509_extensions=v3\nprompt=no\n"
        "[dn]\nCN=localhost\n[v3]\nsubjectAltName=IP:127.0.0.1\n", encoding="ascii")
    subprocess.run(["openssl", "req", "-newkey", "rsa:2048", "-nodes", "-keyout", "key.pem",
                    "-x509", "-days", "1", "-out", "cert.pem", "-config", "cert.cnf"],
                   cwd=work, check=True, stderr=subprocess.PIPE)
    subprocess.run(["keytool", "-importcert", "-noprompt", "-alias", "loopback",
                    "-file", "cert.pem", "-keystore", "trust.jks", "-storepass", "changeit",
                    "-storetype", "JKS"], cwd=work, check=True)
    subprocess.run(["javac", "--release", "8", "-d", work, HERE / "HttpsProbe.java"], check=True)
    subprocess.run(["jar", "cfe", "probe.jar", "HttpsProbe", "HttpsProbe.class"], cwd=work, check=True)


def check(work, url, mode, binary):
    for vm in ("java", binary):
        result = subprocess.run([vm, "-Xmx128m", "-jar", "probe.jar", url, mode],
                                cwd=work, capture_output=True, timeout=180, text=True)
        print(Path(vm).name, result.stdout.strip(), flush=True)
        if result.returncode or result.stderr or not result.stdout.startswith(mode + " "):
            raise RuntimeError(f"{vm} {mode} exited {result.returncode}\n{result.stderr}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=BIN / "tomato")
    binary = parser.parse_args().tomato.resolve(strict=True)
    if not (BIN / "lib/jsse.jar").is_file():
        raise SystemExit("Build with TOMATO_JAVA8_HOME first.")
    with tempfile.TemporaryDirectory() as path:
        work = Path(path)
        (work / "rt.jar").symlink_to(BIN / "rt.jar")
        (work / "lib").symlink_to(BIN / "lib", target_is_directory=True)
        prepare(work)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(work / "cert.pem", work / "key.pem")
        with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
            server.socket = context.wrap_socket(server.socket, server_side=True)
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                url = f"https://127.0.0.1:{server.server_port}/"
                check(work, url, "trusted", binary)
                check(work, url, "untrusted", binary)
            finally:
                server.shutdown()
                thread.join()


if __name__ == "__main__":
    main()
