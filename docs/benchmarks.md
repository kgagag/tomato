# Tomato 性能基准

[Tomato](../README.md) · 简体中文 | [English](benchmarks.en.md)

[内存占用](#百万对象的内存占用) · [GC](#回收期间工作线程要等多久) · [JIT 与 OpenJDK](#单线程-jit-与-openjdk) · [复测](#如何复测) · [早期基准](#早期解释器基准)

按[快速运行](../README.md#快速运行)完成构建后，在项目根目录执行本文命令。

历史 JIT 成绩来自更换后端前的版本。当前 ARM64 和 x86-64 后端可用同一组命令重新测量。[移植回归](platforms.md#本地回归)记录了新旧版本的本机快测。

## 性能概览

### 百万对象的内存占用

[Users.java](../tests/benchmark/Users.java) 把 100 万个 `User` 放进同一个数组，调用 `System.gc()` 后逐个核对字段。把堆上限设为 **32 MiB**，旧版 `9293c523` 抛出 `OutOfMemoryError`。新版在默认解释器、普通 JIT、分层 JIT 搭配并发 GC 三种配置下都输出 `3499996500000`。

每个 `User` 有两个 `int`、一个 `long` 和一个指向共享字符串的引用。普通对象头从 8 字节缩到 4 字节。[类加载器](../src/classloader/class_loader.rs)把一个 `int` 放在对象头后，`long` 正好从偏移量 8 开始。这个[实例布局](runtime.md#运行时怎么组织)没有填充。对象仍按 8 字节对齐，其他字段组合可能留有空隙。引用数组的头部也从 12 字节缩到 8 字节，与基本类型数组一致。

| 指标 | 旧版 `9293c523` | 压缩后 | 节省 |
| --- | ---: | ---: | ---: |
| 单个 `User` | 32 B | 24 B | 25% |
| Full GC 后 Java 堆占用 | 34.47 MiB | 26.83 MiB | 22.1% |
| 进程峰值常驻内存（RSS） | 105.59 MiB | 74.61 MiB | 29.3% |

为了让两版都能跑完，表中实测使用 `-Xmx512m`。在 macOS arm64 上用 release 构建、默认解释器和 Full GC，交替运行两版各 5 次，取中位数。这组用例的进程 CPU 时间从 1.939 秒变为 1.962 秒。

上表记录了早期对象头压缩的收益。后来又用同样的方法，将 `dba7db6a` 和[直接寻址](runtime.md#运行时怎么组织)版本各测 5 次。单个 `User` 仍占 24 字节，Full GC 后两版堆占用均为 28,136,440 字节。进程峰值 RSS 中位数从 70.94 MiB 降到 60.02 MiB，下降 **15.4%**。原来的堆外地址表每个对象需要 4 字节，现在每 8 字节堆空间用 1 位记录对象起点。身份哈希和 GC 辅助表仍会占用额外内存。

在项目根目录复测 32 MiB 堆的用例，改用 `-Xmx512m` 可查看表中的 Full GC 后堆占用。

```sh
cargo build --locked --release --bin tomato
mkdir -p target/users
javac --release 8 -d target/users tests/benchmark/Users.java
jar cfe target/users.jar Users -C target/users .
./target/release/tomato -Xmx32m -verbose:gc -jar target/users.jar
```

### 执行引擎和 JAR 索引占用多少内存

Tomato [按需创建解析缓存](../src/classfile/class.rs)，同一方法的多个栈帧共享方法体。多个线程读取同一个 JAR 时，[共享只读目录索引](../src/classloader/zip_reader.rs)，各自保留读取位置和缓冲区。

在 macOS arm64 上用 Spring Boot 2.7.18 的 [BootChecks](../tests/frameworks/BootChecks.java) 对比这组优化前后的版本。两版都使用 `-Xjit-tiered -Xmx128m`，各预热一次，再交替启动各 6 次。表中是中位数，峰值 RSS 包含整个进程的驻留内存。

| 指标 | 优化前 `1ebbf6f1` | 优化后 `2eb41a1b` |
| --- | ---: | ---: |
| 进程峰值 RSS | 408.77 MiB | 305.59 MiB |
| Spring Boot 日志中的启动时间 | 3.928 秒 | 3.899 秒 |

这个样例的峰值 RSS 下降了 **25.2%**，启动时间基本持平。若依的启动和请求耗时见[单独测试](web.md#启动和首张验证码分别要多久)。

### 回收期间工作线程要等多久

```sh
./test.sh --only concurrent-gc bench-gc
```

第一组检查并发回收的正确性。第二组用[同一个 Java 程序](../tests/concurrency/GcLatency.java)对比两种收集器。32 MiB 堆中保留 12 万个 `int[1]`，主线程连续调用 20 次 `System.gc()`，另一个线程反复读取 `System.nanoTime()`，记录相邻两次读数的最大间隔。

| 指标（5 轮中位数） | Full GC | 并发 GC |
| --- | ---: | ---: |
| 工作线程每轮最长采样间隔 | 2.728 ms | 0.032 ms |
| 连续 20 次回收的观测时长 | 51.140 ms | 18.946 ms |

本机为 macOS arm64，使用 release 版、`-Xjit-tiered -Xjit-threshold=32`。[脚本](../tests/concurrency/run.py)先为每种模式预热一轮，再交替启动进程。采样间隔包含系统调度和读时钟的开销，不能据此推算 GC 停顿上限或 Web 请求延迟。

**并发回收也有成本。** 另用[通用基准](../tests/benchmark/Compare.java)和 [Gson](../tests/benchmark/GsonBench.java) 补测 10 项任务，固定 `-Xjit-tiered -Xmx64m`，只切换收集器。两种模式轮换启动顺序，各跑 7 个进程。先对每个进程的 7 次采样取中位数，再对 7 个进程的结果取中位数。下表选取 4 项，单位为微秒/批。

| 每批任务 | Full GC | 并发 GC | 耗时变化 |
| --- | ---: | ---: | ---: |
| 整数运算 10 万次 | 96.57 | 96.68 | +0.11% |
| 创建 1 万个对象并读取字段 | 225.13 | 268.34 | +19.19% |
| `StringBuilder` 拼接 500 组数据并计算哈希 | 62.13 | 59.94 | −3.51% |
| Gson 解析 20 个 JSON 对象 | 92.20 | 108.55 | +17.73% |

并发 GC 下，Gson 的 7 个进程中位数分布在 96.81 至 212.85 微秒之间，对象分配有一轮达到 1,056.63 微秒。对分配密集的应用，建议同时测量工作线程停顿和处理同一批任务所需的时间。

### 单线程 JIT 与 OpenJDK

**此前对照的 54 项任务校验值全部一致。** [访问开销基准](../tests/benchmark/AccessCost.java)后来新增的 4 项字段写入和更新测试未计入这组数据。 按每项 Tomato 耗时除以 OpenJDK 耗时，再等权取几何平均，普通 JIT 为 **10.51×**，分层 JIT 为 **10.37×**。和加入并发收集器前保存的上一轮标准脚本结果相比，分层 JIT 的每批耗时几何平均下降 0.03%，整体持平。两轮都使用默认 Full GC。

下表选取 18 项，单位为**微秒/批**，越小越快。最后一列用未舍入的分层 JIT 耗时除以 OpenJDK 耗时。集合基准由单线程执行，包括 `ConcurrentHashMap`。

| 每批任务 | `-Xjit` | `-Xjit-tiered` | OpenJDK 17 | 分层 JIT / JDK |
| --- | ---: | ---: | ---: | ---: |
| `ArrayList` 遍历 | 8.45 | 9.11 | 2.95 | 3.09× |
| `ArrayList.get` 随机读取 | 20.77 | 22.19 | 3.00 | 7.40× |
| `ArrayList.add` 含扩容 | 46.07 | 50.60 | 5.17 | 9.80× |
| `HashMap.put` 插入 4,096 个整数键 | 301.07 | 241.03 | 28.01 | 8.61× |
| 整数运算 10 万次 | 102.48 | 96.36 | 48.34 | 1.99× |
| 静态调用 10 万次 | 98.53 | 95.37 | 48.93 | 1.95× |
| 递归 `fib(20)` | 40.94 | 40.57 | 8.75 | 4.64× |
| 65,536 个整数求和 | 34.45 | 34.57 | 15.66 | 2.21× |
| 分 64 次复制 65,536 个整数 | 16.41 | 15.39 | 4.84 | 3.18× |
| 复制、排序并计算 2,048 个整数的哈希 | 71.47 | 72.41 | 18.57 | 3.90× |
| 创建 1 万个对象并读取字段 | 225.96 | 227.35 | 38.41 | 5.92× |
| `StringBuilder` 拼接 500 组数据并计算哈希 | 39.17 | 58.59 | 4.56 | 12.85× |
| Gson 解析 20 个 JSON 对象 | 90.06 | 93.32 | 7.60 | 12.28× |
| `HashMap.get` 用 1,024 个字符串键查询 4,096 次 | 118.48 | 112.73 | 6.03 | 18.68× |
| `HashMap.get` 查询 4,096 个不同字符串键 | 108.42 | 106.80 | 8.36 | 12.78× |
| 自定义链表查询 `find4096` | 44.06 | 50.71 | 3.87 | 13.12× |
| `HashMap.put` 插入 4,096 个字符串键，含扩容 | 336.18 | 322.37 | 29.59 | 10.89× |
| `ConcurrentHashMap.put` 插入 4,096 个整数键 | 4000.19 | 3745.62 | 87.15 | 42.98× |

[分层 JIT](usage.md#开启-jit) 在整数键 `HashMap.put` 上比普通 JIT 耗时少约 20%，在字符串拼接上多约 50%。这些结果反映预热后的执行速度，应用启动和首次请求请看[若依实测](web.md#启动和首张验证码分别要多久)。

### 如何复测

以下命令会构建 release 版，运行基础计时、GC 延迟、并发写入和五组单线程对照。要包含 Gson，请先准备 Gson 2.9.0，也可在命令末尾加 `--download` 下载缺少的依赖。

```sh
./test.sh --only bench-basic bench-gc bench-concurrency bench \
  bench-hashmap bench-access bench-generic bench-collections
```

[对照脚本](../tests/benchmark/compare.py)在 64 MiB 堆上运行同一份 Java 8 字节码。Tomato 使用 Java 8 类库，OpenJDK 17.0.19 使用自带类库。脚本轮换启动 Tomato 解释器、普通 JIT、分层 JIT 和 OpenJDK 的解释、默认两种模式。每项每种模式各跑 3 个独立进程，每个进程先预热至少 350 毫秒，再采样 7 次取中位数，最后取 3 个进程的中位数。

- [通用任务](../tests/benchmark/Compare.java)包含整数运算、方法调用、递归、数组、对象、字符串、集合和 [Gson 解析](../tests/benchmark/GsonBench.java)，共 10 项。
- [字符串键 HashMap](../tests/benchmark/HashMapBench.java)每批处理 4,096 个键，分开测查询、默认容量插入、预设容量插入和覆盖。键的哈希已计算，值已装箱。计时包含首次分配桶数组，逐键读回校验在计时结束后进行。
- [访问开销](../tests/benchmark/AccessCost.java)比较局部变量、字段、getter 和数组读取，以及普通和 `volatile` 字段更新。[自定义类](../tests/benchmark/GenericBench.java)另测链表查询、缓冲区写入和接口调用。
- 用 `python3 -B tests/benchmark/compare.py --tiered --heap-paths` 单独测[数组操作](../tests/benchmark/HeapPaths.java)。每批有 1,024 次迭代，四项分别测混合数组读写、分配并保存 `int[]`、分配并保存 `Object[]` 和每次复制 65 字节。计时结束后检查数组内容。
- 用 `python3 -B tests/benchmark/compare.py --tiered --concurrent-paths` 单线程测[并发容器的基础操作](../tests/benchmark/ConcurrentPaths.java)。每批 4,096 次，启动耗时用毫秒，其余按 ns/次输出。`cas_tab_pair` 每次清空并恢复一个桶，包含两次成功 CAS。`mark_moved` 写入子类标记，`transfer` 模拟单节点桶迁移，用独立数组接收标记。`put_sized` 和 `put_grow` 用连续整数键，包含建表和读取大小。用 `--collections ConcurrentHashMap` 另测乱序键。以上结果不反映多线程竞争。
- 用 `python3 -B tests/benchmark/compare.py --tiered --byte-io` 测[字节缓冲区](../tests/benchmark/ByteTransfers.java)。每次对 65,537 字节计算 CRC32，或将相同区间写入临时文件后读回。读写偏移不同，计时包含文件打开和关闭，未强制刷盘，结果受文件系统缓存影响。
- [集合基准](../tests/benchmark/CollectionsBench.java)覆盖 14 种集合的 33 项操作。每种集合单独启动 JVM，每批处理 4,096 个提前装箱的整数。插入计入扩容，Set 查询一半命中，队列每批入队、出队各 4,096 次。

只测 `ArrayList` 可运行 `python3 -B tests/benchmark/compare.py --tiered --collections ArrayList`。输出中的 `TomatoJIT` 和 `TieredJIT` 分别对应普通和分层 JIT，毫秒数乘以 1,000 得到微秒数。原始样本写入 `target/benchmark*-tiered.csv`。对比两个版本时，用 `--tomato` 分别指定已保存的可执行文件，每轮结束后另存 CSV，避免覆盖。早期解释器结果见[历史基准](#早期解释器基准)。

## 早期解释器基准

从 `4fd3a095` 到 `ea518743`，Tomato 在 10 个单线程任务上的**几何平均加速比为 2.23 倍**。其中数组复制的速度达到原来的 13.33 倍。去掉这一项，其余 9 项的几何平均加速比为 **1.83 倍**。启动时间单独统计。

### 比较 Tomato 和 OpenJDK

以下是 macOS 26.2（arm64）上的一次实测。Tomato 使用 Rust 1.96.0 的 release 构建和 Java 8 类库，OpenJDK 17.0.19 使用自身的类库。各组运行同一份 Java 8 字节码，堆上限均为 `-Xmx64m`，计算结果一致。

表中列出每次完整任务的耗时，单位为**毫秒**，越小越好。优化前的数据来自首次测试，优化后的 Tomato 与两种 OpenJDK 模式在同一轮复测中计时。加速比用旧版耗时除以新版耗时，按未舍入的数据计算。低于 1 表示新版耗时更长。

| 任务 | Tomato 优化前 | Tomato 优化后 | 加速比 | OpenJDK `-Xint` | OpenJDK 默认 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 整数运算 10 万次 | 5.0380 | 4.6752 | 1.08× | 0.4411 | 0.0460 |
| 静态方法调用 10 万次 | 38.6127 | 12.6814 | 3.04× | 1.2375 | 0.0460 |
| 递归计算 `fib(20)` | 6.8742 | 2.4062 | 2.86× | 0.2618 | 0.0086 |
| 65,536 个整数求和 | 4.5203 | 4.6508 | 0.97× | 0.2695 | 0.0151 |
| 分 64 次复制 65,536 个整数 | 0.3310 | 0.0248 | 13.33× | 0.0144 | 0.0047 |
| 复制、排序并计算 2,048 个整数的哈希值 | 2.6555 | 2.7059 | 0.98× | 0.2639 | 0.0184 |
| 创建 1 万个对象并读取字段 | 14.8487 | 5.5806 | 2.66× | 0.3242 | 0.0382 |
| `HashMap.get` 查询 4,096 次 | 11.8766 | 5.1945 | 2.29× | 0.3519 | 0.0061 |
| `StringBuilder` 拼接 500 组数据 | 5.4245 | 2.5190 | 2.15× | 0.2416 | 0.0045 |
| Gson 解析 20 个 JSON 对象 | 4.9950 | 2.5884 | 1.93× | 0.2199 | 0.0073 |
| 启动空程序并退出 | 48.8105 | 47.9492 | 1.02× | 23.5318 | 23.5964 |

为了检查测量波动，又让新旧版本在同一轮交替运行，得到 **2.26 倍**的几何平均加速比。数组求和仍慢了 2.4%，排序则快了 0.9%。这两项没有显示出稳定的加速。

同样处理 65,536 个整数，为什么复制快了这么多，求和却没变快？[`System.arraycopy`](../src/native/java/lang/system.rs) 检查完类型和范围后，可以让堆直接复制整段基本类型数据。求和仍要逐个执行数组读取、加法和循环跳转。静态调用和递归则受益于[方法查找缓存和栈帧内存复用](runtime.md#每次调用方法都要用方法名查表吗)。

按同样的几何平均口径，新版 Tomato 的耗时是 OpenJDK 纯解释模式（`-Xint`）的 **9.95 倍**，是默认模式的 **184.68 倍**。默认模式下，JIT 可以内联方法或消除部分计算。这些倍数只描述表中的 10 个任务，不能直接推算 Web 服务的吞吐量。

### 在本机复测

先按[快速运行](../README.md#快速运行)准备好 `bin/` 里的运行库。在项目根目录运行[对照脚本](../tests/benchmark/compare.py)，它会构建当前版本的 Tomato，用 `javac --release 8` 编译一次测试程序，再分别交给 Tomato 和 OpenJDK 的两种模式运行。

```sh
# 9 个基础任务和启动时间
python3 tests/benchmark/compare.py

# 本地已有 Gson 2.9.0 时，运行表中全部任务
python3 tests/benchmark/compare.py --gson "$HOME/.m2/repository/com/google/code/gson/gson/2.9.0/gson-2.9.0.jar"
```

[基础任务](../tests/benchmark/Compare.java)和 [Gson 任务](../tests/benchmark/GsonBench.java)各预热至少 350 毫秒，再采 7 轮。每轮重复完整任务至少 20 毫秒，用总时间除以完成次数。每种模式启动 3 个进程，先取各进程的中位数，再取三个中位数的中位数。`startup` 从创建进程计到空主程序退出，预跑一次后取 9 次中位数。

脚本输出的 `vs Xint` 和 `vs JIT` 分别是当前 Tomato 耗时除以两种 OpenJDK 模式的耗时。每次运行都会覆盖 `target/benchmark.csv`，比较版本前请另存原始数据。

旧版 `4fd3a095` 尚未包含对照脚本。要复测优化前后的差距，可以在单独的目录检出旧版，复制 `ea518743` 的 `tests/benchmark/` 和同一套 `bin/` 运行库，再从旧版项目根目录执行相同命令。脚本会重新编译该目录下的 Rust 源码。

### 快速测量单次迭代

```sh
python3 tests/benchmark/run.py
```

[基准脚本](../tests/benchmark/run.py) 默认构建 release 版本，也可以用 `--tomato bin/tomato` 指定已有程序。[Java 程序](../tests/benchmark/Benchmark.java) 分别测量整数运算、静态调用、对象分配与字段读取。每项预热一次，再测 5 轮，每轮循环 20,000 次，报告中位数，单位为**纳秒／次迭代**。可用 `--rounds 100000 --samples 7` 增加采样量。
