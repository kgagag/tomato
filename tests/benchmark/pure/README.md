# 纯 Java 算法短测

在仓库根目录执行。先准备 `bin/tomato` 和 JDK 8。脚本优先读取 `JAVA8_HOME`，未设置时使用本地 `target/jikes/amazon-corretto-8.jdk/Contents/Home`。

## 手写 JIT 对比 Cranelift

```sh
python3 tests/benchmark/pure/run.py --cranelift
```

默认对比 `bin/tomato` 和 `bin/tomato-cranelift`，两版均开启分层 JIT，交替运行 53 项、共 3 轮。JDK 8 负责编译和校验。终端显示胜负和综合吞吐变化，完整报告在输出的 `summary.md`。加 `--quick` 可改为单轮短测。

旧版二进制保存在本机，也可用 `--cranelift /path/to/tomato` 指定。换机器后，可用下面的命令从 `pre-native-jit` 标签单独构建旧版。两个版本都应使用 release 构建。

```sh
mkdir -p target bin
old=$(mktemp -d target/cranelift.XXXXXXXX)
git archive pre-native-jit Cargo.toml Cargo.lock rust-toolchain.toml src | tar -x -C "$old"
(cd "$old" && cargo build --release --locked --bin tomato --target-dir target) &&
    install -m 755 "$old/target/release/tomato" bin/tomato-cranelift
```

## 对比 HotSpot 和 Jikes

还需准备 JDK 17。脚本优先读取 `JAVA17_HOME`，未设置时使用 PATH 中的 `java`。

```sh
python3 tests/benchmark/pure/run.py
python3 tests/benchmark/pure/run.py --jikes
python3 tests/benchmark/pure/run.py --list
python3 tests/benchmark/pure/run.py --case sieve matrix --quick
```

默认只跑 Tomato 分层 JIT、HotSpot 8、HotSpot 17。可用 `--tomato`、`--jdk8`、`--jdk17` 指定二进制或 JDK 目录。`--jikes` 使用本机已有的 Jikes RVM，也可通过 `--rvm` 指定启动脚本。在 Apple Silicon 上只有 Jikes 走 Rosetta，成绩单列。

每次在 `target/pure/run-*` 下保存 `summary.md`、`samples.csv`、`gc.csv`、配置、JAR 和进程日志。用 `python3 tests/benchmark/pure/report.py <结果目录>` 从样本重建报告。

## 测量范围

- 48 项基础算法和 5 项综合负载。各组方法名见 [suite.py](suite.py)。用 JDK 8 一次编译成 Java 6 字节码，检查计算类的常量池。计时器、参数解析和输出只在生成的 Driver 中使用。
- 每轮输入种子相同，下一轮递增。HotSpot 8 解释模式生成参考值。每批都核对校验值，排序、查表、循环等还跨算法核对。夹具在计时前生成，排序含复制和校验，建表含遍历校验，时间单位为整批耗时。
- 默认各启动 3 个进程，轮换顺序，堆上限 256 MiB。每项预热 45 ms，再采 7 个至少 8 ms 的样本。单次运行限制两分钟，包含编译和验证，预留 5 秒清理。需要延长预热时可用 `--case` 减少项目。
- 分类按是否在算法内显式分配对象或数组划分。GC 统计包含进程启动和预热，不能从每项时间直接减去。Tomato 未提供停顿时长，报告只记次数。
- 短测适合定位差距，可能包含 JIT 编译和 GC 干扰。表达式与 JSON 解析只接受测试生成的语法，图算法用 BFS 计算无权最短路径，再用 DFS 遍历。
