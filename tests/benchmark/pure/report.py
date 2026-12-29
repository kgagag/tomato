"""Summarize already verified samples. Never mix translated Jikes with the native ranking."""
import csv
import json
import sys
from pathlib import Path
from statistics import geometric_mean, median

from suite import ALLOCATING, CASES, GROUPS


def cranelift_report(folder, cfg, times):
    speed = {k: times["Cranelift", k] / times["Tomato", k] for k in cfg["cases"]}
    wins = sum(r > 1 for r in speed.values())
    losses = sum(r < 1 for r in speed.values())
    result = (f"手写 JIT {wins} 胜 {losses} 负，{len(speed) - wins - losses} 平，"
              f"相对 Cranelift 综合吞吐量 {geometric_mean(speed.values()) - 1:+.2%}")
    lines = ["# 手写 JIT 与旧版 Cranelift", "", result, "",
             f"分层编译，256 MiB 堆，轮换执行 {cfg['runs']} 轮。每项预热 {cfg['warmup_ms']} ms，"
             f"采样 {cfg['samples']} 次，每次至少 {cfg['sample_ms']} ms。结果均与 Java 8 解释执行一致。",
             "", "每批耗时单位为微秒。先取轮内中位数，再取各轮中位数。吞吐变化按各项比值取几何平均。",
             "", "| 分类 | 用例 | Cranelift | 手写 JIT | 吞吐变化 |", "|---|---|---:|---:|---:|"]
    for k in sorted(speed, key=speed.get, reverse=True):
        lines.append(f"| {CASES[k][0]} | {k} | {times['Cranelift', k]/1000:.2f} | "
                     f"{times['Tomato', k]/1000:.2f} | {speed[k]-1:+.1%} |")
    lines += ["", "[原始样本](samples.csv) · [运行参数](config.json) · [GC 数据](gc.csv)"]
    (folder / "summary.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(result)
    print(folder / "summary.md")


def report(folder):
    cfg = json.loads((folder / "config.json").read_text())
    names = cfg["cases"]
    vms = list(cfg["commands"])
    groups = {label: [k for k in names if CASES[k][0] == label] for label, _, _ in GROUPS}
    groups.update({"无显式分配": [k for k in names if k not in ALLOCATING],
                   "含对象或数组分配": [k for k in names if k in ALLOCATING], "全部": names})
    data = {(v, k): [[] for _ in range(cfg["runs"])] for v in vms for k in names}
    with (folder / "samples.csv").open() as f:
        for row in csv.DictReader(f):
            values = data[row["vm"], row["case"]][int(row["round"])]
            if int(row["sample"]) != len(values):
                raise ValueError("样本乱序")
            values.append(int(row["elapsed_ns"]) / int(row["batches"]))
    times = {}
    for key, runs in data.items():
        if any(len(values) != cfg["samples"] for values in runs):
            raise ValueError(f"样本不完整 {key}")
        times[key] = median(map(median, runs))

    if "Cranelift" in vms:
        return cranelift_report(folder, cfg, times)

    def ratio(keys, vm):
        return geometric_mean(times["Tomato", k] / times[vm, k] for k in keys)

    lines = ["# 纯 Java 算法短测", "", cfg["host"], "", *cfg["versions"].values(), "",
             f"每台虚拟机独立启动 {cfg['runs']} 次，堆上限 256 MiB。每项预热 {cfg['warmup_ms']} ms，"
             f"每轮采 {cfg['samples']} 个至少 {cfg['sample_ms']} ms 的样本。"
             "先取进程内中位数，再取各进程中位数。短测可能包含编译开销。", "",
             "每批结果均与 HotSpot 8 解释执行核对。耗时比为 Tomato 耗时除以对方耗时，低于 1 表示 Tomato 更快。", "",
             "## 原生对照", "", "| 分类 | 项数 | 对 HotSpot 8 耗时比 | 对 HotSpot 17 耗时比 |",
             "|---|---:|---:|---:|"]
    for group, keys in groups.items():
        if keys:
            lines.append(f"| {group} | {len(keys)} | {ratio(keys, 'HotSpot8'):.2f} | {ratio(keys, 'HotSpot17'):.2f} |")
    lines += ["", "## 按相对 HotSpot 8 的耗时比降序排列", "", "单位为微秒/批。分组耗时比按用例等权取几何平均。", "",
              "| 分类 | 用例 | Tomato | HotSpot 8 | HotSpot 17 | 对 8 耗时比 | 对 17 耗时比 |",
              "|---|---|---:|---:|---:|---:|---:|"]
    ordered = sorted(names, key=lambda k: ratio([k], "HotSpot8"), reverse=True)
    for k in ordered:
        cells = " | ".join(f"{times[v, k]/1000:.3f}" for v in vms[:3])
        lines.append(f"| {CASES[k][0]} | {k} | {cells} | {ratio([k], 'HotSpot8'):.2f} | {ratio([k], 'HotSpot17'):.2f} |")
    if "Jikes" in vms:
        note = "Jikes 通过 Rosetta 运行 x86_64 代码。" if "arch" in cfg["commands"]["Jikes"] else ""
        lines += ["", "## Jikes RVM 单列参考", "", note + "本组不计入原生对照。单位为微秒/批。", "",
                  "| 用例 | Tomato | Jikes RVM | 耗时比 |", "|---|---:|---:|---:|"]
        for k in names:
            lines.append(f"| {k} | {times['Tomato', k]/1000:.3f} | {times['Jikes', k]/1000:.3f} | {ratio([k], 'Jikes'):.2f} |")
    lines += ["", "## GC 日志汇总", "", "包含准备和预热，各 VM 执行的批次数不同。Tomato 未报告单次暂停耗时。", "",
              "| 虚拟机 | 事件数 | 日志报告时长合计（ms） |", "|---|---:|---:|"]
    with (folder / "gc.csv").open() as f:
        gc = list(csv.DictReader(f))
    for v in vms:
        rows = [r for r in gc if r["vm"] == v]
        total = sum(int(r["events"]) for r in rows)
        ms = "—" if v == "Tomato" else "%.2f" % sum(float(r["reported_ms"]) for r in rows)
        lines.append(f"| {v} | {total} | {ms} |")
    lines += ["", "[原始样本](samples.csv) · [运行参数](config.json) · [GC 数据](gc.csv) · [共同字节码](pure.jar)"]
    (folder / "summary.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    for v in vms[1:]:
        print(f"Tomato / {v}  {ratio(names,v):.3f}x")
    print(folder / "summary.md")


if __name__ == "__main__":
    report(Path(sys.argv[1]))
