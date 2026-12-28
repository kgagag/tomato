"""Time one Java 6 JAR on Tomato and Jikes RVM, with a separate result oracle."""
import argparse
import csv
import hashlib
import os
from pathlib import Path
import platform
from statistics import geometric_mean, median
import subprocess
import tempfile
from time import perf_counter_ns
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
WORK = Path(os.environ.get("JIKES_BUILD_DIR", ROOT / "target/jikes")).resolve()
CASES = {
    "arithmetic": "整数乘加 100,000 次",
    "static_call": "静态调用 100,000 次",
    "fib20": "递归 fib(20)",
    "array_sum": "求和 65,536 个 int",
    "arraycopy": "分 64 次复制 65,536 个 int",
    "sort": "复制、排序和校验 2,048 个 int",
    "objects": "分配并遍历 10,000 个对象",
    "list_get": "ArrayList 顺序读取 4,096 次",
    "hash_cached": "已缓存的 String.hashCode 4,096 次",
    "hashmap_get": "HashMap.get 4,096 次",
    "hashmap_put": "新建 HashMap 并插入 4,096 个键",
    "string": "StringBuilder 拼接 500 项并计算哈希",
}


def build(folder, javac):
    jar = folder / "bench.jar"
    subprocess.run([javac, "-source", "1.6", "-target", "1.6", "-Xlint:-options",
                    "-encoding", "UTF-8", "-g:none", "-d", folder,
                    HERE / "Benchmark.java", HERE / "JikesBench.java"], check=True)
    with ZipFile(jar, "w") as out:
        out.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nMain-Class: JikesBench\r\n\r\n")
        for cls in sorted(folder.glob("*.class")):
            code = cls.read_bytes()
            if int.from_bytes(code[6:8], "big") != 50:
                raise RuntimeError(f"{cls.name} 不是 Java 6 字节码")
            out.writestr(cls.name, code)
    return jar


def run(cmd, log, timeout=180):
    start = perf_counter_ns()
    p = subprocess.run(cmd, cwd=ROOT, capture_output=True, timeout=timeout)
    duration = perf_counter_ns() - start
    log.write_bytes(p.stdout + p.stderr)
    if p.returncode:
        raise RuntimeError(f"进程退出码 {p.returncode}，详见 {log}")
    return p.stdout.decode().splitlines(), duration


def samples(lines, expected, sample_ms):
    data = {k: [] for k in CASES}
    for line in lines:
        if not line.startswith("RESULT "):
            continue
        _, case, index, elapsed, count, result = line.split()
        ns, n = int(elapsed), int(count)
        if (case not in data or int(index) != len(data[case]) or n <= 0 or
                ns < sample_ms * 1_000_000 or result != expected.setdefault(case, result)):
            raise RuntimeError(f"样本或校验值错误 {line}")
        data[case].append((ns, n, result))
    for case, rows in data.items():
        if len(rows) != 7:
            raise RuntimeError(f"{case} 只收到 {len(rows)} 个样本，预期 7 个")
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rvm", type=Path, help="Jikes RVM 发行目录的 rvm 启动脚本")
    parser.add_argument("--tomato", type=Path)
    parser.add_argument("--jdk", type=Path, help="用于编译和独立校验的 JDK 8 目录")
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--warmup-ms", type=int, default=1000)
    parser.add_argument("--sample-ms", type=int, default=75)
    args = parser.parse_args()
    if min(args.runs, args.warmup_ms, args.sample_ms) <= 0:
        parser.error("轮数和计时时间必须为正数")

    mac = platform.system() == "Darwin"
    rosetta = mac and platform.machine() == "arm64"
    target = "x86_64-osx" if mac else "x86_64-linux"
    rvm = (args.rvm or WORK / "JikesRVM/dist" / ("production_" + target) / "rvm").resolve()
    default = "target/x86_64-apple-darwin/release/tomato" if rosetta else "target/release/tomato"
    tomato = (args.tomato or ROOT / default).resolve()
    jdk = args.jdk or Path(os.environ.get("JAVA8_HOME", WORK / "amazon-corretto-8.jdk/Contents/Home"))
    for binary in (rvm, tomato, jdk / "bin/javac", jdk / "bin/java"):
        if not os.access(binary, os.X_OK):
            parser.error(f"缺少可执行文件 {binary}，可指定 --rvm、--tomato 和 --jdk")
    # Apple Silicon 两边都走 x86_64，避免用原生 ARM64 对比转译后的 Jikes。
    prefix = ["arch", "-x86_64"] if rosetta else []
    vms = {"Tomato": [*prefix, tomato, "-Xjit-tiered"],
           "Jikes": [*prefix, "/bin/bash", rvm]}
    WORK.mkdir(exist_ok=True, parents=True)
    folder = Path(tempfile.mkdtemp(prefix="results-", dir=WORK))
    print("输出目录", folder, flush=True)
    jar = build(folder, jdk / "bin/javac")
    checks = {}
    oracle, _ = run([jdk / "bin/java", "-Xint", "-jar", jar, "0", "0"], folder / "oracle.log")
    samples(oracle, checks, 0)
    timings = {k: {vm: [] for vm in vms} for k in ["startup", *CASES]}
    with (folder / "samples.csv").open("w", newline="") as file:
        writer = csv.writer(file)
        writer.writerow(["vm", "case", "process", "sample", "elapsed_ns", "batches", "checksum"])
        for startup in (True, False):
            # 启动计时包含启动器、打印 READY 和退出。先各跑一次，排除首次转译和冷文件缓存。
            for i in range(-1 if startup else 0, args.runs):
                for vm in (list(vms) if i % 2 == 0 else list(reversed(vms))):
                    command = [*vms[vm], "-Xmx128m", "-jar", jar]
                    if startup:
                        lines, ns = run(command, folder / f"startup-{vm}-{i}.log")
                        if lines != ["READY"]:
                            raise RuntimeError(f"{vm} 启动检查失败 {lines[:3]}")
                        if i >= 0:
                            timings["startup"][vm].append(ns)
                            writer.writerow([vm, "startup", i, 0, ns, 1, "READY"])
                        continue
                    log = folder / f"{vm}-{i}.log"
                    lines, _ = run([*command, str(args.warmup_ms), str(args.sample_ms)], log,
                                   120 + len(CASES) * (args.warmup_ms + 7 * args.sample_ms) / 1000)
                    for case, rows in samples(lines, checks, args.sample_ms).items():
                        timings[case][vm].append(median(ns / n for ns, n, _ in rows))
                        for index, row in enumerate(rows):
                            writer.writerow([vm, case, i, index, *row])
                    file.flush()
                    print(f"{i + 1}/{args.runs} {vm} 全部校验通过", flush=True)

    report(folder, args, timings, vms, rosetta)


def report(folder, args, timings, vms, rosetta):
    env = "macOS ARM64，两个 JVM 均经 Rosetta 执行 x86_64" if rosetta else platform.platform()
    lines = ["# Tomato 与 Jikes RVM 实测", "", env,
             f"\n每台 JVM 启动 {args.runs} 个测试进程，交替执行。每项预热 {args.warmup_ms} ms，"
             f"采 7 个至少 {args.sample_ms} ms 的样本。先取进程内中位数，再取进程间中位数。"
             "每批结果均与 JDK 解释执行核对。两边最大堆均为 128 MiB，使用各自的类库与 GC。",
             "\n启动包含启动脚本、输出 READY 和退出，用毫秒计。其他项目为微秒/批。耗时比小于 1 表示 Tomato 更快。",
             "\n| 任务 | Tomato | Jikes RVM | Tomato / Jikes | Tomato 耗时更低的轮数 |",
             "|---|---:|---:|---:|---:|"]
    ratios = []
    for key, values in timings.items():
        unit = 1e6 if key == "startup" else 1e3
        t, j = (median(values[vm]) / unit for vm in vms)
        label = CASES.get(key, "启动（ms）")
        wins = sum(a < b for a, b in zip(values["Tomato"], values["Jikes"]))
        lines.append(f"| {label} | {t:.3f} | {j:.3f} | {t / j:.3f} | {wins}/{args.runs} |")
        if key != "startup":
            ratios.append(t / j)
    lines += [f"\n不含启动，{len(ratios)} 项等权几何平均耗时比为 **{geometric_mean(ratios):.3f}**。",
              "\nHashMap 使用预先算过哈希的字符串键，插入包含建表。数组排序、字符串和集合均包含类库实现的差别。",
              f"\n[原始样本](samples.csv) · [校验基准](oracle.log) · [共用 JAR](bench.jar)"
              f"\n\nJAR SHA-256 `{hashlib.sha256((folder / 'bench.jar').read_bytes()).hexdigest()}`"]
    for name, command in vms.items():
        lines.append(f"\n{name} `{' '.join(map(str, command))} -Xmx128m -jar bench.jar "
                     f"{args.warmup_ms} {args.sample_ms}`")
    report = "\n".join(lines) + "\n"
    (folder / "summary.md").write_text(report, encoding="utf-8")
    print(report)


if __name__ == "__main__":
    main()
