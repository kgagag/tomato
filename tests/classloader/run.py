"""Run the same application and isolated plugin bytecode on OpenJDK and Tomato."""
import argparse
from pathlib import Path
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]


def build(work):
    app, plugin, lib = (work / name for name in ("app", "plugin", "lib"))
    for path in (app, plugin, lib):
        path.mkdir()
    javac = ["javac", "--release", "8"]
    # Compile two versions with the same binary name, keeping the plugin off the application path.
    parent = work / "Plugin.java"
    parent.write_text((HERE / "Plugin.java").read_text().replace("counter = 7", "counter = 1"))
    subprocess.run([*javac, "-d", app, HERE / "LoaderProbe.java", parent], check=True)
    subprocess.run([*javac, "-cp", app, "-d", plugin, HERE / "Plugin.java"], check=True)
    subprocess.run([*javac, "-d", lib, HERE / "Library.java"], check=True)
    jar, library = work / "app.jar", work / "library.jar"
    subprocess.run(["jar", "cfe", jar, "probe.LoaderProbe", "-C", app, "."], check=True)
    subprocess.run(["jar", "cf", library, "-C", lib, "."], check=True)
    return ["-Xmx32m", "-jar", jar, plugin, library]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=ROOT / "target/release/tomato")
    parser.add_argument("--concurrent-gc", action="store_true")
    args = parser.parse_args()
    flags = ["-Xgc:concurrent"] if args.concurrent_gc else []
    label = "[Concurrent GC #" if args.concurrent_gc else "[Full GC #"
    with tempfile.TemporaryDirectory() as tmp:
        options = build(Path(tmp))

        def run(*cmd):
            result = subprocess.run([*cmd, *options], cwd=ROOT, timeout=60, capture_output=True, text=True)
            if result.returncode or "Exception in thread" in result.stderr or "panicked" in result.stderr:
                raise RuntimeError(f"{cmd}\n{result.stdout}\n{result.stderr[-2500:]}")
            return result.stdout.strip(), result.stderr

        expected, _ = run("java")
        if not expected.endswith("tomato/test/LoaderJar passed"):
            raise RuntimeError(expected)
        print(expected)
        for mode in ("-Xint", "-Xjit", "-Xjit-tiered"):
            actual, log = run(args.tomato.resolve(), *flags, mode, "-Xjit-threshold=32", "-verbose:jit", "-verbose:gc")
            if label not in log:
                raise RuntimeError(f"{mode}: loader callback did not trigger GC")
            if mode != "-Xint" and log.count("executed method probe/Plugin.value()I ") < 3:
                raise RuntimeError(f"{mode}: expected compiled calls on all three definitions")
            if actual != expected:
                raise RuntimeError(f"{mode}: {actual!r}, expected {expected!r}")
            print(f"LoaderProbe {mode} passed")
        print(f"{len(expected.splitlines())} class loader checks matched OpenJDK in 3 modes")


if __name__ == "__main__":
    main()
