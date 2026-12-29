"""Build the dependency-free Java workloads once and compare the installed VMs."""
import argparse
import csv
import hashlib
import json
import os
import platform
import re
import shutil
import signal
import subprocess
import tempfile
from pathlib import Path

from report import report
from suite import CASES, EQUIVALENT, HERE, build

ROOT = HERE.parents[2]
JIKES = Path(os.environ.get("JIKES_BUILD_DIR", ROOT / "target/jikes"))
JDK8 = JIKES / "amazon-corretto-8.jdk/Contents/Home"


def arguments():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--tomato", type=Path, default=ROOT / "bin/tomato")
    p.add_argument("--jdk8", type=Path, default=os.getenv("JAVA8_HOME", JDK8))
    p.add_argument("--jdk17", type=Path, default=os.getenv("JAVA17_HOME"))
    p.add_argument("--cranelift", nargs="?", type=Path, const=ROOT / "bin/tomato-cranelift",
                   metavar="PATH", help="Compare only with the old Tomato JIT (default: bin/tomato-cranelift)")
    p.add_argument("--jikes", action="store_true", help="Include Jikes separately (Rosetta on Apple Silicon)")
    p.add_argument("--rvm", type=Path, help="Path to the Jikes rvm launcher, implies --jikes")
    p.add_argument("--case", dest="cases", nargs="+", choices=CASES, metavar="ID")
    p.add_argument("--list", action="store_true")
    p.add_argument("--quick", action="store_true", help="Smoke test only, one short process per VM")
    p.add_argument("--runs", type=int)
    p.add_argument("--warmup-ms", type=int)
    p.add_argument("--sample-ms", type=int)
    p.add_argument("--samples", type=int)
    p.add_argument("--seed", type=int, default=2026)
    args = p.parse_args()
    if args.list:
        for key, (group, cls) in CASES.items():
            print(group, cls, key)
        p.exit()
    if args.cranelift and (args.jikes or args.rvm):
        p.error("--cranelift 仅对比两个 Tomato 版本，请单独运行 --jikes")
    args.cases = args.cases or list(CASES)
    if len(args.cases) != len(set(args.cases)):
        p.error("不能重复选择同一用例")
    for name, standard, quick in [("runs", 3, 1), ("warmup_ms", 45, 30),
                                  ("sample_ms", 8, 5), ("samples", 7, 3)]:
        if getattr(args, name) is None:
            setattr(args, name, quick if args.quick else standard)
        if not 1 <= getattr(args, name) <= 2147483647:
            p.error(f"{name} 必须是正整数且不超过 Java int 上限")
    if not 1 <= args.seed <= 2147483648 - args.runs:
        p.error("每轮种子必须在 1 到 2147483647 之间")
    return args


def machines(args):
    j8 = args.jdk8.resolve() / "bin/java"
    flags = ["-Xjit-tiered", "-verbose:gc"]
    vms = {"Tomato": [args.tomato.resolve(), *flags]}
    if args.cranelift:
        vms["Cranelift"] = [args.cranelift.resolve(), *flags]
    else:
        j17 = args.jdk17.resolve() / "bin/java" if args.jdk17 else shutil.which("java")
        vms["HotSpot8"] = [j8, "-verbose:gc"]
        vms["HotSpot17"] = [j17, "-verbose:gc"]
    if args.jikes or args.rvm:
        mac = platform.system() == "Darwin"
        target = "x86_64-osx" if mac else "x86_64-linux"
        launcher = args.rvm or JIKES / "JikesRVM/dist" / ("production_" + target) / "rvm"
        prefix = ["arch", "-x86_64"] if mac and platform.machine() == "arm64" else []
        vms["Jikes"] = [*prefix, "/bin/bash", launcher.resolve(), "-X:gc:verbose=1"]
        if not launcher.is_file():
            raise RuntimeError(f"找不到 Jikes RVM 启动器 {launcher}")
    # Even in a two-JIT comparison, Java 8 supplies the independent reference results.
    for name, cmd in {**vms, "HotSpot8": [j8]}.items():
        if not cmd[0] or not shutil.which(str(cmd[0])):
            raise RuntimeError(f"找不到 {name} 的可执行文件 {cmd[0]}")
    info = {}
    jdks = [("HotSpot8", "1.8", j8)]
    if "HotSpot17" in vms:
        jdks.append(("HotSpot17", "17", vms["HotSpot17"][0]))
    for name, version, java in jdks:
        output = subprocess.check_output([java, "-XshowSettings:properties", "-version"],
                                         text=True, stderr=subprocess.STDOUT)
        properties = dict(line.lstrip().split(" = ", 1) for line in output.splitlines() if " = " in line)
        vm = properties.get("java.vm.name", "")
        arch = properties.get("os.arch", "")
        if properties.get("java.specification.version") != version or "Server VM" not in vm:
            raise RuntimeError(f"请指定正确的 {name} 目录，检测到 {vm} {properties.get('java.version')}")
        if platform.machine() in ("arm64", "aarch64") and arch not in ("aarch64", "arm64"):
            raise RuntimeError(f"{name} 需要原生 ARM64 版本，实际为 {arch}")
        info[name] = f"{vm} {properties['java.version']} ({arch})"
    return vms, info


def execute(cmd, log):
    with log.open("wb") as out:
        # The Jikes shell launcher can have a child VM. Stop both on timeout or Ctrl-C.
        with subprocess.Popen(cmd, cwd=ROOT, stdout=out, stderr=subprocess.STDOUT,
                              start_new_session=True) as result:
            try:
                result.wait()
            except BaseException:
                try:
                    os.killpg(result.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                raise
    if result.returncode:
        raise RuntimeError(f"退出码 {result.returncode}，详见 {log}")
    return log.read_text(encoding="utf-8", errors="replace").splitlines()


def oracle(lines, cases):
    values = {}
    for line in lines:
        if line.startswith("CHECK "):
            _, name, value = line.split()
            if name in values:
                raise RuntimeError(f"重复的参考结果 {name}")
            values[name] = int(value)
    if list(values) != cases:
        raise RuntimeError("解释器参考结果不完整")
    for names in EQUIVALENT:
        if len({values[k] for k in names.split() if k in values}) > 1:
            raise RuntimeError(f"等价算法结果不一致 {names}")
    return values


def validate(lines, expected, args):
    rows = []
    order = [(key, i) for key in expected for i in range(-1, args.samples)]
    for line in lines:
        if line.startswith("WRONG "):
            raise RuntimeError(line)
        if not line.startswith("RESULT "):
            continue
        _, key, index, ns, batches, value = line.split()
        index, ns, batches, value = map(int, (index, ns, batches, value))
        target = args.warmup_ms if index == -1 else args.sample_ms
        if (len(rows) >= len(order) or order[len(rows)] != (key, index)
                or value != expected[key] or batches <= 0 or ns < target * 1000000):
            raise RuntimeError(f"样本校验失败 {line}，参考值 {expected.get(key)}")
        rows.append((key, index, ns, batches, value))
    if len(rows) != len(order):
        raise RuntimeError(f"样本不完整，收到 {len(rows)}，预期 {len(order)}")
    return rows


def gc_stats(name, lines):
    # Process totals include setup and warmup. Jikes buffers its GC log until exit.
    text = "\n".join(lines)
    if name in ("Tomato", "Cranelift"):
        return len(re.findall(r"\[Full GC #\d+\]", text)), ""
    if name == "HotSpot8":
        times = re.findall(r"\[(?:Full )?GC .*?, ([0-9.]+) secs\]", text)
        return len(times), sum(map(float, times)) * 1000
    if name == "HotSpot17":
        times = re.findall(r"GC\(\d+\) Pause .*? ([0-9.]+)ms", text)
    else:
        times = re.findall(r"\[GC \d+ Start .*? ([0-9.]+) ms\]", text)
    return len(times), sum(map(float, times))


def main():
    args = arguments()
    vms, info = machines(args)
    seconds = args.runs * len(vms) * len(args.cases) * (args.warmup_ms + args.samples * args.sample_ms) / 1000
    if seconds > 105:
        raise SystemExit("计划计时超过 105 秒，请缩短时间或减少用例，整轮上限 2 分钟")
    root = ROOT / "target/pure"
    root.mkdir(parents=True, exist_ok=True)
    folder = Path(tempfile.mkdtemp(prefix="run-", dir=root))
    print(folder, flush=True)
    jar = build(folder, args.jdk8.resolve(), args.cases)
    meta = dict(vars(args), host=platform.platform(), versions=info, commands=vms,
                jar_sha256=hashlib.sha256(jar.read_bytes()).hexdigest(),
                tomato_sha256=hashlib.sha256(args.tomato.read_bytes()).hexdigest())
    if args.cranelift:
        meta["cranelift_sha256"] = hashlib.sha256(args.cranelift.read_bytes()).hexdigest()
        if meta["cranelift_sha256"] == meta["tomato_sha256"]:
            raise SystemExit("两个 Tomato 可执行文件完全相同，请检查 --cranelift 路径")
    (folder / "config.json").write_text(json.dumps(meta, indent=2, default=str), encoding="utf-8")
    with (folder / "samples.csv").open("w", newline="") as data, (folder / "gc.csv").open("w", newline="") as gc:
        measurements = csv.writer(data)
        collections = csv.writer(gc)
        measurements.writerow(["vm", "round", "seed", "case", "sample", "elapsed_ns", "batches", "checksum"])
        collections.writerow(["vm", "round", "events", "reported_ms"])
        for i in range(args.runs):
            seed = str(args.seed + i)
            common = ["-Xmx256m", "-jar", jar, seed]
            ref = execute([args.jdk8.resolve() / "bin/java", "-Xint", *common, "0", "0", "0"],
                          folder / f"oracle-{i}.log")
            expected = oracle(ref, args.cases)
            offset = i % len(vms)
            for name in list(vms)[offset:] + list(vms)[:offset]:
                log = folder / f"{name}-{i}.log"
                print(f"{i + 1}/{args.runs} {name} seed={seed}", flush=True)
                lines = execute([*vms[name], *common, str(args.warmup_ms), str(args.sample_ms),
                                 str(args.samples)], log)
                try:
                    rows = validate(lines, expected, args)
                except RuntimeError as e:
                    raise RuntimeError(f"{e}，详见 {log}") from e
                for row in rows:
                    if row[1] >= 0:
                        measurements.writerow([name, i, seed, *row])
                collections.writerow([name, i, *gc_stats(name, lines)])
                data.flush()
                gc.flush()
    report(folder)


def stop_run(signum, frame):
    raise SystemExit("本轮已到时间上限，保留已完成的日志和样本，不生成不完整排名")


if __name__ == "__main__":
    # macOS and Linux. Leave five seconds for tearing down a launcher and its VM.
    signal.signal(signal.SIGALRM, stop_run)
    signal.alarm(115)
    try:
        main()
    finally:
        signal.alarm(0)
