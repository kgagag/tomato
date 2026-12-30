# 构建与运行 Tomato

[Tomato](../README.md) · 简体中文 | [English](usage.en.md)

[构建](#构建) · [运行 JAR](#运行-jar) · [GC](#选择垃圾收集器) · [JIT](#开启-jit) · [不用 Maven](#不使用-maven-构建) · [Java 8 类库](#完整的-java-8-类库)

## 构建

需要 rustup、JDK 17 和 Maven。[rust-toolchain.toml](../rust-toolchain.toml) 指定 Rust 1.96.0、rustfmt 和 Clippy。仓库自带 Java 8 的 [rt.jar](../jre/lib/rt.jar)，可以使用 JDK 17 编译 Java 8 字节码。以下命令已在 macOS 和 OpenJDK 17 上验证。

```sh
git clone https://gitee.com/dogqin/tomato.git
cd tomato
./build.sh
./bin/tomato tomato/test/ThreadCounterDemo
```

[ThreadCounterDemo](../jre/src/tomato/test/ThreadCounterDemo.java) 启动两个线程，各调用 1000 次同一个实例的同步方法。主线程用 `join()` 等待它们结束，成功时会看到 `synchronized count=2000`。

[build.sh](../build.sh) 把虚拟机、原版 Java 8 类库和独立的测试包放进 `bin/`。macOS 也可以在 Finder 中双击 [build.command](../build.command)。Windows 用户可在项目根目录运行 [build.bat](../build.bat)，然后执行 `bin\tomato.exe tomato/test/ThreadCounterDemo`。

需要优化版时，运行 `./build.sh --pgo`。脚本用[独立的 Java 程序](../jre/tools/PgoTraining.java)收集运行数据，让 Rust 编译器据此重新编译 release 版。两次编译的程序都要与 OpenJDK 算出相同结果，才会安装到 `bin/tomato`。普通 `./build.sh` 仍安装调试版。

PGO 需要 `llvm-profdata`。脚本会查找 Rust 工具链、PATH 和 macOS 的 Xcode 命令行工具。缺少时可运行 `rustup component add llvm-tools`，也可以用 `LLVM_PROFDATA` 指定工具的完整路径。要测试刚安装的版本，运行 `python3 tests/benchmark/compare.py --tomato bin/tomato`。

构建完成后，在项目根目录运行以下命令。主类名用 `/` 分隔，虚拟机参数放在主类前面。

```sh
# 捕获除零异常
./bin/tomato tomato/test/TryCatchTest01

# 运行全部已注册的 Java 回归用例
./bin/tomato tomato/test/Test
```

省略主类时默认运行 `tomato/test/Test`。启动器保留环境中的 `RUST_LOG` 和 `RUST_BACKTRACE` 设置。需要查看运行耗时时可执行 `RUST_LOG=info ./bin/tomato tomato/test/ThreadCounterDemo`。

## 运行 JAR

也可以运行带有 `Main-Class` 的 Java 8 应用 JAR。两种写法都将后续参数传给 `main(String[] args)`。

```sh
./bin/tomato -jar app.jar 番茄 "hello world"
./bin/tomato app.jar 番茄 "hello world"
```

启动器读取清单主段，支持续行。缺少 JAR 路径、无法打开文件或读不到主类声明时，启动器以状态码 2 退出。Tomato 从应用 JAR 加载业务类和依赖类。JDK 8 的资源查找可以使用清单的 `Class-Path`，例如让 Spring 从目录扫描组件。

**Spring Boot 2 嵌套 JAR**　遇到 `org.springframework.boot.loader.JarLauncher` 时，Tomato 读取 `Start-Class` 并直接调用应用的 `main`。[启动器](../src/classloader/boot_jar.rs) 自动在私有临时目录展开 `BOOT-INF/classes` 和各个依赖 JAR，按 `BOOT-INF/classpath.idx` 排序，未指定时沿用包内顺序。依赖保持独立，原包不变。正常退出、启动失败和解包中途出错都会触发清理。强制终止仍可能留下临时文件。

**启动失败时**，先看标准错误。主类静态初始化失败会打印 Java 异常栈和原因链，退出码为 1。若 JVM 初始化时就耗尽了堆，错误中的 `heap` 和 `requested` 分别表示堆容量和本次申请的字节数。

**启动器的资源上限** 独立于 `-Xmx`。应用 JAR 的清单和 Boot 的 `classpath.idx` 各限 4 MiB。Boot 外层最多 10 万条目，展开到磁盘的应用文件与依赖 JAR 合计最多 2 GiB，依赖 JAR 内部合计最多 100 万条目。超限时以状态码 2 退出。这些限制只覆盖启动器处理的内容，仍应使用可信的应用包。

可选的同名 `<jar>.d/` 目录在类路径最前面，能覆盖类和资源，只使用可信目录。嵌套包启动时，由 Spring Boot 自己决定是否在后台预热。这个启动方式把解包后的类和依赖交给系统类加载器，仍未接入 Boot 专用的加载器和嵌套 URL 协议。

只改 Rust 时，用 `cargo run --locked -- tomato/test/Test` 编译并运行最新代码。修改 Java 源码后需要重新打包 `tomato-tests.jar`，可以重跑 `./build.sh`。

## 选择垃圾收集器

默认 Java 堆上限为 4 MiB，用 `-Xmx` 调整。收集器和 JIT 可以独立选择。下面用 256 KiB 的小堆让同一个[双线程测试](../jre/src/tomato/test/FullGcThreadTest.java)频繁触发回收。

```sh
./bin/tomato -Xgc:full       -Xmx256k -verbose:gc tomato/test/FullGcThreadTest
./bin/tomato -Xgc:concurrent -Xmx256k -verbose:gc tomato/test/FullGcThreadTest
```

每次运行应看到两行 `tomato/test/FullGcThreadTest passed`。第一项检查等待中的线程醒来后还能读到原数组，第二项检查两个线程并发分配数组时的计算结果。`-verbose:gc` 会在标准错误中打印 `[Full GC #…]` 或 `[Concurrent GC #…]`。

| 模式 | Java 工作线程 | 回收后的空间 |
| --- | --- | --- |
| [Full GC](runtime.md#full-gc)（默认，`-Xgc:full`） | 所有线程到达安全点后一起暂停，回收结束后恢复 | 把存活对象移到堆前部，空闲空间连成一片 |
| [并发 GC](runtime.md#并发-gc)（`-Xgc:concurrent`） | 各线程分别提交栈里的引用后继续执行，后台线程同时标记和清扫 | 存活对象留在原地，合并相邻空闲块，必要时一个对象可以分散存放 |

并发 GC 的初始触发线是堆容量的 70%。标记期间，线程改写强引用时会把新旧引用都交给[收集器](../src/memory/concurrent_gc.rs)，避免漏掉仍在使用的对象。并发模式不会自动切回 Full GC。调用 `System.gc()` 的线程会等待回收完成，申请不到空间的线程也可能等待。

堆空间不足时，Java 程序可以捕获 `OutOfMemoryError`，释放引用后重试。如果 [GC 工作线程](../src/memory/gc.rs) 在回收时崩溃或通信中断，堆可能只更新了一部分。Tomato 会向标准错误输出诊断并以状态码 1 终止整个进程。嵌入 Rust 应用时也会终止宿主进程。

**空闲空间足够，却找不到一整块怎么办？** [碎片测试](../tests/concurrency/FragmentationProbe.java)在 2 MiB 堆里创建 320 个 4 KiB 数组，隔一个释放一个，再申请一个 900 KiB 数组。一次实测中，[分配器](../src/memory/free_list.rs)用 74 块空间装下了它。测试还检查了重叠复制、再次回收后的数据和相邻存活数组。实际块数取决于堆布局。

这种做法能复用空洞，物理地址仍然分散。[跨块访问](runtime.md#分散的空闲空间)需要查段表，依赖连续地址的 JIT 指令会回到解释器执行。对齐和线程预留的空间也有成本。

## 开启 JIT

用分层 JIT 再跑一次[双线程计数器](../jre/src/tomato/test/ThreadCounterDemo.java)。这个示例很短，默认的后台编译可能在程序结束前来不及完成。为了观察编译过程，这里用 `-Xjit-sync` 同步编译，并把热点阈值降到 16。

```sh
./bin/tomato -Xjit-tiered -Xjit-sync -Xjit-threshold=16 -verbose:jit tomato/test/ThreadCounterDemo
```

在标准错误中查找 `executed loop` 和 `executed method`。前者表示 `run()` 的循环已切换到机器码，后者表示编译后的 `increment()` 已经执行。`promoted` 表示优化版替换了基础版。两个线程的日志顺序可能不同，最终计数仍应为 `synchronized count=2000`。

虚拟机参数放在主类或 `-jar` 前面。选用一种执行模式即可。

| 参数 | 执行方式 | 默认热点阈值 | 每线程缓存入口数 |
| --- | --- | ---: | ---: |
| 不加参数或 `-Xint` | 解释执行，`-Xint` 优先于所有 JIT 选项 | — | — |
| `-Xjit` | 直接编译优化版，优先考虑执行速度 | 1,000 | 1,024 |
| `-Xjit-startup` | 降低首次编译开销，持续使用基础版 | 1,000 | 4,096 |
| `-Xjit-tiered` | 先生成基础版，持续执行的热点再升级到优化版 | 320 | 4,096 |

[编译器](../src/jit/compiler.rs)把 Java 操作数栈上的值转换成虚拟寄存器，再由 [ARM64 后端](../src/jit/backend/arm64/mod.rs)分配寄存器并生成机器码。即使方法只调用一次，长循环也能在中途切换到机器码，这叫栈上替换（OSR）。[分层编译](jit.md#分层编译)时，Java 线程负责翻译字节码，后台线程负责生成和发布机器码。多个线程可以复用同一份编译结果。

可以用 `-Xjit-threshold=1000` 调整热点阈值，用 `-Xjit-cache-entries=2048` 调整缓存容量。缓存满时，CLOCK 算法优先保留近期复用过的入口。`-Xjit-stats` 在退出时报告编译与回退情况，`-Xjit-stats=500000` 每进入机器码 50 万次输出一次[累计统计](jit.md#怎样看-jit-统计)。

Tomato 自动使用 Java 标准库内建函数，无需启动参数。

| 标准库类 | 优化范围 |
|---|---|
| `Object` | getClass、equals、hashCode、clone |
| `System` | identityHashCode、arraycopy、nanoTime、currentTimeMillis |
| `String`、`StringBuilder` | 哈希、比较、字符读取、追加和拼接 |
| `Arrays` | equals 和 fill 的八种基本类型整数组重载 |
| `Math`、`StrictMath`、数值包装类 | 数学运算、整数位运算、浮点位转换 |

`-Xintrinsics-stats` 仅用于诊断。程序退出时向标准错误输出 JIT 方法替换的命中次数和显式回退次数。统计不包含解释器、未编译调用、整段拼接融合或进入替换前的类型检查。统计会在生成的代码中插入调用，测速度时请省略该参数。

如果热点方法依赖的类还在初始化，普通 JIT 和分层 JIT 会先让解释器继续执行。等这个方法再次达到热点阈值，编译器会检查类是否已就绪，再决定是否[重试编译](../tests/jit/RetryProbe.java)。升级到优化版失败时，已有的基础版仍可继续运行。

### 一次遍历怎样执行

[集合基准](../tests/benchmark/CollectionsBench.java)用下面的循环遍历一个 `List<Integer>`，返回值用来核对访问顺序和计算结果。

```java
int hash = 1;
for (int key : list) hash = 31 * hash + key;
return hash;
```

1. **找到实际调用的方法。** 解释器按常量池下标缓存解析结果。JIT 可以在同一个调用点内联最多两种接收者类型。无法继续内联时，可以调用已编译的方法，或在解释器执行完子方法后回到调用者的机器码。
2. **减少循环内的重复工作。** [循环优化](../src/jit/compiler/optimizer/loops.rs)先沿原路径执行。确认引用和长度在选定路径上保持不变后，后续迭代可以复用它们、[合并下标检查](../src/jit/compiler/optimizer/loops/bounds.rs)，并把未逃逸的小对象的部分 `int` 字段暂存在寄存器里。迭代器仍在堆上分配，元素仍逐个读取并检查类型。
3. **保留异常发生时的进度。** 如果遇到 `null`、类型变化或越界，先写回已完成的迭代，再从当前轮开头执行原代码。[回归测试](../tests/jit/GuardProbe.java)用 `items[cursor.index++]` 检查出错时游标只增加一次。

这套优化根据指令和数据依赖选择路径。访问 `volatile` 实例字段或静态字段的方法暂不启用这项循环优化，所选路径也不能有外部调用、同步或共享写入。

JIT 目前只面向 macOS 和 Linux 上的小端 ARM64，本地验证平台为 macOS arm64。其他平台显式请求 JIT 时会收到错误提示，使用默认解释器或加 `-Xint` 即可。它支持[字段和数组访问](../src/jit/compiler/heap.rs)、部分[直接递归](../src/jit/compiler/recursion.rs)、静态初始化中的热点循环、带异常表方法的正常路径和同步实例方法。锁竞争、静态同步方法和异常派发仍交给解释器。详见[从操作数栈到机器码](jit.md)。

## 不使用 Maven 构建

准备好 Cargo 和 JDK，在项目根目录执行以下命令。这个流程用 Cargo 直接启动解释器，后续示例中的 `./bin/tomato` 可替换为 `cargo run --locked --`。

```sh
mkdir -p bin target/java-classes
find jre/src/tomato -name '*.java' > target/java-sources.txt
javac -encoding UTF-8 -source 8 -target 8 \
  -bootclasspath jre/lib/rt.jar \
  -d target/java-classes @target/java-sources.txt
jar cf bin/tomato-tests.jar -C target/java-classes tomato
cp jre/lib/rt.jar bin/
javac -encoding UTF-8 -d target jre/tools/RuntimeData.java
java -cp target RuntimeData bin/lib bin/tomato-tests.jar
cargo run --locked -- tomato/test/ThreadCounterDemo
```

## 为什么有两个 JAR？

Tomato 直接执行 Java 8 标准库的字节码。以 `Thread.start()` 为例，重复启动检查、线程组管理和 `join()` 都由 JDK 实现。遇到 `start0()` 这样的 Native 方法时，解释器才调用 [Rust 实现](../src/native/java/lang/thread.rs) 创建操作系统线程。

[类加载器](../src/classloader/class_loader.rs) 在当前目录、`bin/` 和可执行文件所在目录查找运行文件。先查标准库，再按启动方式选择一个应用包。旧的 `rt-mod.jar` 不再参与加载。

应用可以使用 [自定义 ClassLoader](../src/classloader/loader.rs) 或 `URLClassLoader` 加载插件。两个加载器各自定义同名类时，静态字段、初始化结果和类型身份互相独立。委派给同一个父加载器时可以共享接口。运行 `./test.sh --only classloader` 与 OpenJDK 对照。暂不支持类卸载。

| 文件 | 何时使用 |
| --- | --- |
| `rt.jar` | 默认使用仓库自带的 Java 8 标准库。装有配套的 `lib/rt.jar` 时优先使用后者 |
| `lib/jce.jar`、`lib/jsse.jar`、`lib/resources.jar` 和 `lib/ext/sunjce_provider.jar` | 按安装情况加载加密、TLS 和标准库资源 |
| `lib/charsets.jar` 和 `lib/ext/bcprov.jar` | 可选的扩展字符集和 Bouncy Castle 加密提供者 |
| `tomato-tests.jar` | 直接指定主类或省略主类时加载，包含 [Java 测试程序](../jre/src/tomato/test) |
| `-jar app.jar` | 应用类、依赖和资源从 `app.jar` 读取，不需要 `tomato-tests.jar` |

[启动过程](../src/runtime/vm.rs) 先注册主线程，让 `Thread.currentThread()` 在构造过程中就能返回它。随后调用 JDK 的 `ThreadGroup`、`Thread` 构造器，再执行 `System.initializeSystemClass()` 初始化系统属性和标准流，最后初始化系统类加载器并准备进入应用的 `main`。

[RuntimeData](../jre/tools/RuntimeData.java) 在构建时把 JDK 的时区表和货币表放到 `bin/lib/`，将新版货币表转换为 Java 8 所需的 v2 格式。完整 JDK 的 XML 序列化资源来自 `lib/resources.jar`，缺少此包时才将编码表、实体表和默认输出属性补到 `tomato-tests.jar`。运行时 `java.home` 指向包含 `lib/` 的目录，部署时请一起复制 `lib/`。

## 完整的 Java 8 类库

仓库自带的 `rt.jar` 是 Windows 版，在 macOS 上可运行完整的 `tomato/test/Test`。它的 `WindowsFileSystem` 无法识别 Unix 工作目录。要在 macOS 上运行 NIO 差分测试、加密、HTTPS 和全部框架用例，请指定一套完整的 Linux 版 JDK 8 或 JRE 8 类库。构建仍使用本机 JDK，只读取指定目录里的类库和数据文件。

```sh
TOMATO_JAVA8_HOME=/path/to/jdk8 ./build.sh
```

构建工具会复制 JCE、SunJCE、`java.security` 和加密策略文件。若发行版包含 JSSE，还会把配套的 `rt.jar`、`jsse.jar`、`resources.jar`、证书库、时区表和货币表一同装到 `bin/lib/`。JSSE 调用的 JDK 内部 API 会随版本变化，因此同一次运行只使用一份 `rt.jar`。Tomato 仍负责执行 Java 字节码。

已在 macOS 上用 Amazon Corretto 8 的 Linux 版类库验证。可选文件不随仓库分发。后续构建会沿用已安装的文件。若要恢复仓库默认配置，可先将 `bin/lib/` 移到备份目录，取消设置 `TOMATO_JAVA8_HOME` 和 `TOMATO_BCPROV_JAR`，再运行 `./build.sh`。

如果改了 Java 代码却仍看到旧结果，检查项目根目录是否有旧的 `tomato-tests.jar` 遮住了 `bin/` 下的新文件。Cargo 只负责编译 Rust 部分。
