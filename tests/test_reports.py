#!/usr/bin/env python3
"""Check status lines from the Java test runners and standalone main methods."""

import argparse
from collections import Counter
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
TESTS = ROOT / "jre/src/tomato/test"


def reports(binary, name):
    proc = subprocess.run([binary, "tomato/test/" + name], cwd=ROOT, timeout=30,
                          capture_output=True, text=True)
    pattern = r"^tomato/test/(\S+) (passed|failed)$"
    if re.search(pattern, proc.stderr, re.M):
        raise RuntimeError(f"{name}: test status printed to stderr instead of stdout")
    lines = re.findall(pattern, proc.stdout, re.M)
    if name in ("Test", "Test0"):
        for line in proc.stdout.splitlines():
            if not re.fullmatch(pattern, line):
                raise RuntimeError(f"{name}: unexpected output {line!r}")
    failures = [cls for cls, status in lines if status == "failed"]
    if proc.returncode or failures or not lines:
        raise RuntimeError(f"{name}: exit {proc.returncode}, failed={failures}, "
                           f"reports={len(lines)}\n{proc.stderr[-500:]}")
    return Counter(cls for cls, _ in lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=ROOT / "bin/tomato")
    parser.add_argument("--loopback", action="store_true", help="include local socket tests")
    args = parser.parse_args()
    binary = args.tomato.resolve(strict=True)
    suite = reports(binary, "Test")
    legacy = reports(binary, "Test0")
    if legacy - suite or sum(legacy.values()) != 148:
        raise RuntimeError(f"Test0: unexpected reports {legacy - suite}, total={sum(legacy.values())}")
    count = 0
    for source in sorted(TESTS.glob("*.java")):
        name = source.stem
        if name in ("Test", "Test0"):
            continue
        if not args.loopback and name in ("LoopbackHttpTest", "ThreadSocketTest", "SocketLifecycleTest",
                                          "NioSocketTest", "NioClientTest", "NioDatagramTest"):
            continue
        code = source.read_text(encoding="utf-8")
        if "Result." not in code or not re.search(r"public\s+static\s+void\s+main\s*\(", code):
            continue
        label = "TestPrimitives" if name == "SimpleBasicTypeTestRunner" else name
        expected = Counter({label: suite.get(label, 1)})
        actual = reports(binary, name)
        if actual != expected:
            raise RuntimeError(f"{name}: expected {expected}, got {actual}")
        count += 1
    print(f"Test: {sum(suite.values())}, Test0: {sum(legacy.values())}, standalone: {count}")


if __name__ == "__main__":
    main()
