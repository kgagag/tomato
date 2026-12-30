# 平台、构建与验证

Tomato 共用一套字节码解释器、JIT 前端和 GC。Rust 在编译时选择 ARM64 或 x86-64 后端。程序启动后按宿主能力选择可选指令。同一份 x86-64 二进制可以在没有 AVX2 的 CPU 上使用。

| 构建目标 | 本轮验证范围 |
| --- | --- |
| macOS ARM64 | Apple Silicon 本机执行解释器、JIT 和两种 GC |
| macOS x86-64 | Rosetta 执行生成的 x86-64 机器码，包括 System V 和 Win64 调用测试 |
| Linux x86-64 | 交叉链接 ELF 和 Rust 测试程序，待 Linux 实机回归 |
| Windows x64 | 交叉链接 GNU 工具链的 EXE 和 Rust 测试程序，待 Windows 实机回归 |
| Linux ARM64 | 保留后端和 CI 配置，本轮未在 Linux ARM64 运行 |

这里的 x86 指 64 位 x86-64。没有 32 位 x86 后端。Rosetta 用于验证指令执行，不能据此推断 Intel 或 AMD 处理器的吞吐量。Windows 的动态展开表、WinSock 和可执行页权限还需要在 Windows 上实际验证。

## 本机运行

构建使用 Rust、JDK 17 和 Maven。文件、网络和框架测试建议用完整的目标平台 JDK 8 提供类库。`TOMATO_JAVA8_HOME` 指向 JDK 8 目录，PATH 中的 `java` 和 `javac` 仍使用 JDK 17。

Linux 或 macOS 使用以下命令。macOS 上完整回归使用已解压的 Linux Java 8 类库。

```sh
TOMATO_JAVA8_HOME=/path/to/jdk8 ./build.sh
cargo build --locked --release --bin tomato
./target/release/tomato -Xjit-tiered -Xjit-stats -Xmx64m tomato/test/ThreadCounterDemo
python3 tests/platform/run.py --tomato target/release/tomato
```

Windows x64 安装 MSVC C++ 构建工具和 Windows SDK 后，在 PowerShell 中执行以下命令。

```powershell
$env:TOMATO_JAVA8_HOME = 'C:\Java\jdk8'
.\build.bat
.\bin\tomato.exe -Xjit-tiered -Xjit-stats -Xmx64m tomato/test/ThreadCounterDemo
python tests/platform/run.py --tomato bin/tomato.exe
python tests/jit.py --tomato bin/tomato.exe
python tests/jit.py --concurrent-gc --tomato bin/tomato.exe
```

`ThreadCounterDemo` 的预期结果为 `synchronized count=2000`。[通道测试](../tests/platform/PlatformProbe.java)分别在解释器和分层 JIT 下检查文件直接缓冲区、Selector 唤醒、回环 TCP 连接及数据收发。也可以在 Unix 上执行 `./test.sh --only platform`。Windows 版 JDK 8 创建选择器时需要完整的安全提供者。仓库自带的精简 `rt.jar` 缺少部分运行数据。

## 从 Mac 或 Linux 交叉编译

[脚本](../tools/cross-x64.sh)使用 Zig 0.14.1 编译 C 依赖并链接程序，构建辅助文件保存在 `target/cross/`。Linux 使用 glibc 2.28 作为目标，Windows 使用 GNU 工具链生成 Win64 程序。先把 `zig` 加入 PATH。

```sh
rustup target add x86_64-unknown-linux-gnu x86_64-pc-windows-gnu
./tools/cross-x64.sh linux
./tools/cross-x64.sh windows
./tools/cross-x64.sh linux --tests
./tools/cross-x64.sh windows --tests
```

产物在 `target/x86_64-unknown-linux-gnu/release/tomato` 和 `target/x86_64-pc-windows-gnu/release/tomato.exe`。`--tests` 只编译和链接测试。交叉编译没有打包 JDK 8 类库，部署时需要按[构建说明](usage.md#构建)准备 `bin/rt.jar`、`bin/lib/` 和测试用的 `bin/tomato-tests.jar`。

## 源码导航

| 要改什么 | 从哪里看 |
| --- | --- |
| 字节码翻译、方法调用、回退 | [编译入口](../src/jit/compiler.rs)、[翻译](../src/jit/compiler/translate.rs)、[退出](../src/jit/compiler/exit.rs) |
| 循环、对象及保护条件优化 | [优化器](../src/jit/compiler/optimizer/)、[堆操作](../src/jit/compiler/heap/) |
| 寄存器和机器码 | [共享分配器](../src/jit/backend/alloc.rs)、[ARM64](../src/jit/backend/arm64/)、[x86-64](../src/jit/backend/x86_64/) |
| CPU 指令选择 | [能力检测和公共入口](../src/cpu/mod.rs)、[NEON](../src/cpu/arm64.rs)、[SSE4.1 与 AVX2](../src/cpu/x86_64.rs) |
| 可执行页和网络等待 | [Unix](../src/os/unix/)、[Windows](../src/os/windows/) |
| Java 8 Native 和类库差异 | [方法注册](../src/native/native/registry.rs)、[java](../src/native/java/)、[sun.nio](../src/native/sun/nio/) |
| 对象布局、引用、回收 | [堆](../src/runtime/heap/)、[GC](../src/memory/gc/)、[并发 GC](../src/memory/concurrent_gc.rs) |
| 方法解析、线程与异常 | [分派](../src/interpreter/instructions/opcode_invoke/resolve.rs)、[监视器](../src/runtime/threads/monitor.rs)、[错误类型](../src/common/error/) |

Java 方法之间使用内部调用约定。调用 Rust 辅助函数才切换到宿主 ABI。x86-64 的 [ABI 实现和测试](../src/jit/backend/x86_64/abi.rs)覆盖前四个或六个参数走寄存器、其余参数走栈的情况。Win64 在调用点还保留 32 字节参数区。[Windows 代码内存](../src/os/windows/code_memory.rs)在发布前撤销写权限，刷新指令缓存并注册展开信息。

`-Xjit-stats` 在退出时列出 CPU 能力。x86-64 按能力选用 POPCNT、LZCNT、SSE4.1 和 AVX2。没有对应指令时，位计数使用基础指令，依赖 SSE4.1 的浮点舍入可回到解释器。ARM64 在支持 LSE 时使用 CASAL 和 STSETL，否则使用独占读写循环。连续长字符串按 UTF-16 码元分组计算哈希值，输入仍逐个读取 32 位原子单元。不足一组的尾部、短字符串和分段数组保留标量路径。


## 本地回归

以下数据来自 Apple Silicon 上的本轮开发。Windows GNU 和 Linux x86-64 各链接了虚拟机及 12 个 Rust 测试程序。MSVC 目标通过了 `cargo check --all-targets`，依赖的 C 库使用 Zig 的 MinGW 目标编译，未使用微软 SDK 链接。远端 CI 未运行。

| 检查 | macOS ARM64 | macOS x86-64（Rosetta） |
| --- | ---: | ---: |
| Rust release 测试 | 202 通过，2 忽略 | 198 通过，2 忽略 |
| OpenJDK 差分 | 2,413 一致 | 2,413 一致 |
| Java 主测试、Test0、单独入口 | 1,565、148、213 | 1,565、148、213 |
| Netty | 36 通过 | 36 通过 |
| Spring Boot 普通和嵌套 JAR | 各 26 项检查通过 | 各 26 项检查通过 |
| 两种 GC 下的 JIT、并发和类加载 | 通过 | 通过 |
| 8 线程、60 秒并发 GC 压测 | 12,430 次回收 | 11,979 次回收 |

通道测试用了 Linux 版 Java 8 类库，另外在隔离目录中使用仓库的 Windows 版 `rt.jar`，补入本机已有的安全配置、JCE 和 JSSE。两种处理器下的解释器和分层 JIT 均通过。该组合仅用于检查类库接口，正式使用应选择同一发行版的完整 JDK 8。Rosetta 报告支持 SSE4.1 和 POPCNT，本机没有执行 AVX2 和 LZCNT 快速路径。

在 ARM64 上用 `python3 tests/benchmark/compare.py --quick --tomato <可执行文件>` 交替运行 `pre-x86-64-jit` 和 `7aebda29` 各 3 次。下表取每个任务耗时的中位数。一次 HashMap 任务包含 4,096 次缓存键查询。

| 任务 | 移植前 | 移植后 | 耗时变化 |
| --- | ---: | ---: | ---: |
| 启动 | 59.405 ms | 59.342 ms | −0.1% |
| 数组复制 | 6.239 µs | 5.559 µs | −10.9% |
| 对象创建和字段访问 | 16.388 µs | 15.169 µs | −7.4% |
| 字符串拼接及哈希 | 18.796 µs | 17.156 µs | −8.7% |
| HashMap 查询 | 7.290 µs | 8.411 µs | +15.4% |

其余 5 项变化在 2% 内。快测只用于发现回退。旧版在单线程实验中省掉了引用槽的 acquire 读取。新版本在省略对象起始位检查时[恢复了该读取](../src/jit/compiler/optimizer/loops/emit.rs)。单独切回旧读取方式后，HashMap 两次为 7.442 和 7.458 µs，说明它是本轮回退的主要因素。保留 acquire，保证跨线程发布时的读顺序。
