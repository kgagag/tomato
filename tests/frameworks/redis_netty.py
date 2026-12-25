"""Compare Netty-based Redis clients on OpenJDK and Tomato with a disposable Redis."""
import argparse
from pathlib import Path
import subprocess
import tempfile

from redis_check import server
from run import ROOT, compile_group, dependency

LETTUCE = [
    "io.lettuce:lettuce-core:6.3.2.RELEASE", "io.projectreactor:reactor-core:3.6.5",
    "org.reactivestreams:reactive-streams:1.0.4",
    *[f"io.netty:netty-{part}:4.1.109.Final" for part in
      ("common", "buffer", "transport", "resolver", "codec", "handler", "transport-native-unix-common")],
]
CLIENTS = {"lettuce": LETTUCE, "redisson": ["org.redisson:redisson-all:3.27.2"]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--client", choices=CLIENTS, required=True)
    parser.add_argument("--tomato", type=Path, default=ROOT / "target/release/tomato")
    parser.add_argument("--download", action="store_true")
    args = parser.parse_args()
    binary = args.tomato.resolve(strict=True)
    group = args.client.capitalize()
    with tempfile.TemporaryDirectory(prefix="tomato-redis-") as folder:
        work = Path(folder)
        compile_group(work, group, [dependency(j, args.download) for j in CLIENTS[args.client]])
        jar = work / "tomato-tests.jar"
        subprocess.run(["jar", "ufe", jar, "tomato.test." + group + "Checks"], check=True)
        with server(work) as port:
            def run(vm, mode):
                print(group, mode, flush=True)
                cmd = [vm] if mode == "java" else [vm, "-" + mode]
                proc = subprocess.run([*cmd, "-Xmx128m", "-jar", jar, port, mode], cwd=ROOT,
                                      text=True, stdout=subprocess.PIPE, timeout=90, check=True)
                lines = proc.stdout.splitlines()
                print(*lines, sep="\n", flush=True)
                return lines

            expected = run("java", "java")
            count = 9 if args.client == "redisson" else 8
            if len(expected) != count or len(set(expected)) != count:
                raise SystemExit(f"Unexpected {group} output: {expected}")
            for mode in ("Xint", "Xjit", "Xjit-tiered"):
                if run(binary, mode) != expected:
                    raise SystemExit(f"{group} {mode} output differs from OpenJDK")
            print(f"{group}: {len(expected)} checks matched in all 3 Tomato modes")


if __name__ == "__main__":
    main()
