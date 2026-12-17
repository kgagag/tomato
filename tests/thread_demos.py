#!/usr/bin/env python3
"""Run each Java threading demo in a fresh process, even if a previous demo failed."""

import argparse
from pathlib import Path
import subprocess
import sys
import tempfile

from differential import ROOT, TESTS, compile_tests


def run(command, work, timeout):
    try:
        proc = subprocess.run(command, cwd=work, capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        return [], f"timeout after {timeout}s"
    lines = proc.stdout.splitlines()
    # The local Tomato launcher currently prints this line before the Java entry point.
    if lines[:1] == ["aaaa"]:
        lines = lines[1:]
    if proc.returncode or 'Exception in thread ' in proc.stderr:
        error = next((s for s in proc.stderr.splitlines() if 'Exception in thread ' in s),
                     f"exit {proc.returncode}")
        return lines, error
    return lines, None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, help="use an existing Tomato executable")
    parser.add_argument("--timeout", type=int, default=10, help="seconds per process")
    args = parser.parse_args()
    if not args.tomato:
        subprocess.run(["cargo", "build", "--locked", "--bin", "tomato", "--target-dir", "target"],
                       cwd=ROOT, check=True)
    binary = (args.tomato or ROOT / "target/debug/tomato").resolve(strict=True)
    demos = sorted(TESTS.glob("Thread*Demo.java"))
    if not demos:
        sys.exit("No thread demos found")
    failures = 0
    with tempfile.TemporaryDirectory(prefix="tomato-threads-") as directory:
        work = Path(directory)
        compile_tests(work, None)
        for source in demos:
            name = "tomato/test/" + source.stem
            expected, java_error = run(["java", "-cp", "rt-mod.jar", name.replace("/", ".")],
                                       work, args.timeout)
            actual, vm_error = run([binary, name], work, args.timeout)
            passed = bool(expected) and not java_error and not vm_error and expected == actual
            print(name, "passed" if passed else "failed")
            print("  OpenJDK:", *expected, java_error or "")
            if not passed:
                failures += 1
                print("  Tomato:", *actual, vm_error or "", sep="\n    ")
    print(f"{len(demos) - failures} passed, {failures} failed")
    return int(failures != 0)


if __name__ == "__main__":
    sys.exit(main())
