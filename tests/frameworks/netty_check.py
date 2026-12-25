"""Compare independent Netty checks on OpenJDK and Tomato, using loopback only."""

import argparse
from pathlib import Path
import subprocess
import tempfile

from run import ROOT, LOGS, compile_group, dependency

VERSION = "4.1.109.Final"
MODULES = ("common", "buffer", "resolver", "transport", "codec")
CASES = ("heap", "direct", "pooled", "codec", "loop", "server", "multi", "client", "duplex")


def run(vm, command, jar, case, timeout):
    log = LOGS / f"Netty-{case}.{vm}.log"
    try:
        result = subprocess.run([*command, "-Xmx128m", "-jar", jar, case], cwd=ROOT,
                                capture_output=True, timeout=timeout)
        code, stdout, stderr = result.returncode, result.stdout, result.stderr
    except subprocess.TimeoutExpired as exc:
        code, stdout, stderr = "timeout", exc.stdout or b"", exc.stderr or b""
    log.write_bytes(f"exit={code}\nstdout\n".encode() + stdout + b"\nstderr\n" + stderr)
    if code or stdout.splitlines() != [f"Netty {case} passed".encode()]:
        print(f"FAIL {vm} {case} (exit={code}) {log}", flush=True)
        if stderr:
            print(stderr.decode("utf-8", "replace").strip(), flush=True)
        return False
    print(f"PASS {vm} {case}", flush=True)
    return True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=ROOT / "bin/tomato")
    parser.add_argument("--download", action="store_true", help="Fetch missing JARs from Maven Central")
    parser.add_argument("--timeout", type=int, default=45)
    parser.add_argument("--case", nargs="+", choices=CASES, default=CASES)
    args = parser.parse_args()
    binary = args.tomato.resolve(strict=True)
    jars = [dependency(f"io.netty:netty-{name}:{VERSION}", args.download) for name in MODULES]
    LOGS.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(prefix="tomato-netty-") as folder:
        work = Path(folder)
        compile_group(work, "Netty", jars)
        jar = work / "tomato-tests.jar"
        subprocess.run(["jar", "ufe", jar, "tomato.test.NettyChecks"], check=True)
        modes = {"java": ["java"], "Xint": [binary, "-Xint"],
                 "Xjit": [binary, "-Xjit"], "Xjit-tiered": [binary, "-Xjit-tiered"]}
        failures = 0
        for case in args.case:
            for vm, command in modes.items():
                if not run(vm, command, jar, case, args.timeout):
                    failures += 1
        print(f"Netty {VERSION}: {failures} failed out of {len(args.case) * len(modes)} runs")
        return int(failures != 0)


if __name__ == "__main__":
    raise SystemExit(main())
