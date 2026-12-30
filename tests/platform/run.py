"""在当前宿主和当前 Java 8 类库上测试文件、回环网络与选择器。"""
import argparse
from pathlib import Path
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--tomato", type=Path, required=True)
    vm = parser.parse_args().tomato.resolve()
    source = Path(__file__).with_name("PlatformProbe.java").resolve()
    with tempfile.TemporaryDirectory(prefix="tomato-platform-") as work:
        jar = Path(work) / "probe.jar"
        subprocess.run(["javac", "--release", "8", "-d", work, source], check=True)
        subprocess.run(["jar", "cfe", jar, "PlatformProbe", "-C", work,
                        "PlatformProbe.class"], check=True)
        for flags in (["-Xint"], ["-Xjit-tiered", "-Xjit-threshold=1"]):
            result = subprocess.run([vm, *flags, "-jar", jar], stdout=subprocess.PIPE,
                                    timeout=30, check=True, text=True)
            if result.stdout.splitlines() != ["FileChannel passed", "Selector passed"]:
                raise SystemExit(result.stdout)
            print(flags[0], "FileChannel and Selector passed")


if __name__ == "__main__":
    main()
