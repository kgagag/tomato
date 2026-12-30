# Tomato 测试指南

[Tomato](../README.md) · 简体中文 | [English](testing.en.md)

[批量验证](#批量验证) · [本地结果](#本地回归结果) · [复现 CI](#复现-ci) · [新增用例](#新增用例) · [OpenJDK 差分](#与-openjdk-做差分测试) · [框架测试](#框架测试)

完整测试包含机器码执行检查。CI 配置包含 Linux ARM64、Linux x86-64 和 Windows x64。各目标的本机验证范围和测试命令见[平台说明](platforms.md)。

## 批量验证

准备好[构建工具](../README.md#快速运行)和 Python 3.8 以上版本，在项目根目录运行一次命令。

```sh
./test.sh
```

[批量脚本](../tests/run_all.py) 编译当前源码到 `target/release/tomato`，更新 Java 测试包和运行库，保留已安装的 `bin/tomato`。它逐组执行原有脚本。构建失败时，依赖新构建的组会跳过，避免误测旧二进制。

| 默认组 | 检查内容 |
|---|---|
| `fmt`、`clippy`、`rust`、`rust-release` | 格式、静态检查、调试版和发布版 Rust 测试 |
| `java` | `Test`、`Test0`、独立入口和六个本机网络入口 |
| `diff` | OpenJDK 差分，自动加入本机可用的 Gson 和 Spring IoC |
| `classloader` | 自定义类加载器委派、同名类隔离和独立 JAR 加载 |
| `threads`、`concurrency`、`jit` | 线程示例、1 至 8 线程与 Full GC、机器码执行和回退 |
| `concurrent-gc` | 运行解释器、普通 JIT 和分层 JIT，检查跨块分配、并发引用转移、小堆回收、引用队列和直接缓冲区 |
| `unsafe`、`fastjson` | Unsafe 行为、Fastjson2 2.0.53 和本地若依包里的 Fastjson2 |
| `https` | 使用临时证书检查信任及拒绝路径，需要 OpenSSL 和 keytool |
| `json`、`file`、`crypto`、`excel`、`net` | [25 项框架测试](../tests/frameworks/README.md)，每组独立执行 |
| `netty`、`redis`、`lettuce`、`redisson` | Netty 缓冲区、编解码、TCP 双端、Jedis 互操作和基于 Netty 的 Redis 客户端 |
| `boot`、`boot-nested`、`boot-redis`、`boot-nested-redis`、`boot-nested-lettuce` | Spring Boot 普通包和嵌套包，分别验证本地缓存及临时 Redis |

网络用例需要监听回环端口。完整覆盖需要[配套的 Java 8 类库](usage.md#完整的-java-8-类库)、本机 `redis-server` 和框架依赖。框架默认从本机缓存读取，加 `--download` 可下载缺失的 JAR。Redis 测试使用临时实例。Fastjson2 测试只读取若依包里的依赖。

```sh
./test.sh --list
./test.sh --only java diff jit
./test.sh --only netty --tomato bin/tomato
./test.sh --download
./test.sh --bench
```

`--tomato` 复用指定二进制和已安装的 Java 测试包，跳过构建。以下项目按需启用。

| 命令 | 额外范围 |
|---|---|
| `./test.sh --jdbc` | 增加[只读 JDBC 和 MyBatis](#mysql-jdbc-和-mybatis)，从环境读取数据库配置 |
| `./test.sh --only jdbc-transactions` | 在专用测试库中使用会话临时表验证写入、提交和回滚 |
| `./test.sh --ruoyi-port 8090` | 追加已运行的本机若依验证码检查，不提交登录表单 |
| `./test.sh --only ruoyi-startup --ruoyi-port 8091` | 使用本地配置及空闲端口启动若依，测量登录页和验证码，随后关闭该进程 |
| `./test.sh --bench` | 追加基础计时、堆访问、并发和[五组性能对比](benchmarks.md#性能概览)，用 `--list` 查看单组名称 |

只测性能时，用 `--only` 选择分组。比如 `./test.sh --only bench-hashmap bench-collections` 只比较 HashMap 和其他集合。堆访问实验使用 `./test.sh --only bench-heap`，先验证堆布局和回收复用，再用三个独立的 Rust 测试进程比较两种写入方式。详见[实验说明](runtime-hardening.md)。其余分组为 `bench-basic`（基础计时）、`bench-concurrency`（并发吞吐）、`bench`（经典场景及可选 Gson）、`bench-access`（访问开销）和 `bench-generic`（自定义类）。

每次运行在 `target/test-results/` 下新建目录。打开 `summary.md` 可点进各组日志，`summary.json` 供脚本读取。统计单位是组，包含构建步骤。不同组会重复验证部分 Java 用例，不能把各组数字相加当作独立用例总数。

任何一组失败，脚本会继续跑其他组，最后返回 1。环境不满足的组显示 `SKIP`。用 `--only` 或 `--jdbc` 点名的组若无法执行，也返回 1。未启用的组单独列出。

运行 `./test.sh --only classloader` 单独验证[加载器](../tests/classloader/run.py)。脚本编译 Java 8 字节码，把应用和插件分开放置，再对照 OpenJDK 与 Tomato 的解释、JIT 和分层 JIT 模式。[8 组检查](../tests/classloader/LoaderProbe.java) 覆盖父优先和子优先、反射和静态字段、跨加载器链接、初始化失败隔离、6 个线程同时加载、数组、直接缓冲区和 `URLClassLoader`。脚本还核对 Full GC 日志和三份同名方法的机器码执行记录。

运行 `./test.sh --only netty` 可在 OpenJDK 和 Tomato 的三种模式下验证 [Netty 4.1.109.Final](../tests/frameworks/NettyChecks.java)。共 9 个场景，包括用普通套接字分别验证客户端与服务端、多连接收发，以及 `duplex` 双端测试。双端测试在同一台虚拟机内启动 Netty 客户端和服务端，分两个缓冲区发送 UTF-8 文本并核对回传内容。

### 本地回归结果

本地使用已构建的 release 版运行 `./test.sh --tomato target/release/tomato`，28 组全部通过。下表汇总完整回归和后续专项复测的结果。各组有重叠，检查数量不能直接相加。

| 复测命令 | 本地结果与范围 |
| --- | --- |
| `./test.sh --only rust rust-release` | 调试版和发布版各通过 139 项 Rust 测试 |
| `./test.sh --only java` | `Test` 通过 1,565 项，`Test0` 通过 148 项。[独立程序](../tests/test_reports.py)默认检查 207 个，批量脚本加上 6 个本机网络程序，共 213 个 |
| `./test.sh --only diff` | [OpenJDK 差分](#与-openjdk-做差分测试)基础 2,413 项，本机另有 Gson 5 项、Spring IoC 13 项，共 2,431 项结果一致。需要完整的 Java 8 类库 |
| `./test.sh --only classloader` | [8 项检查](../tests/classloader/LoaderProbe.java)在解释器、普通 JIT 和分层 JIT 下均与 OpenJDK 一致，覆盖父子委派、同名类隔离和并发加载 |
| `./test.sh --only concurrency` | 12 种线程数与执行模式组合、6 次引用测试、18 次[内存模型与类初始化测试](runtime-hardening.md#验证范围)通过 |
| `./test.sh --only concurrent-gc` | 三种执行模式共通过 51 次运行，覆盖内存可见性、类初始化、[跨线程传递引用](../tests/concurrency/ConcurrentGcProbe.java)、跨块数组、堆耗尽后恢复、引用队列和直接缓冲区 |

[JIT 专项测试](../tests/jit.py)核对 JitProbe 的 227 行输出，并检查机器码确实执行过。[分层编译测试](../tests/jit/TieredProbe.java)检查跨方法调用、GC、异常和缓存淘汰。[集合测试](../tests/jit/CollectionProbe.java)覆盖虚方法分派、同步调用、扩容和循环中途切换到机器码。

### 复现 CI

[Tomato CI](../.github/workflows/ci.yml) 用 Corretto 8 提供运行库，用 JDK 17 编译并做差分对照。它还在两种 GC 下验证类加载和 JIT。要在本机复现，请准备 Python 3 和[构建工具](../README.md#快速运行)，将 `TOMATO_JAVA8_HOME` 指向完整的 JDK 8 目录，确保 `java` 和 `javac` 使用 JDK 17。

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
./build.sh
python3 tests/test_reports.py
python3 tests/unsafe.py
python3 tests/jit.py
python3 tests/concurrency/run.py --tomato bin/tomato --rounds 0
cargo build --locked --release --bin tomato
./test.sh --tomato target/release/tomato --only diff classloader concurrent-gc
python3 -B tests/classloader/run.py --tomato target/release/tomato --concurrent-gc
python3 -B tests/jit.py --tomato target/release/tomato --concurrent-gc
git status --short
```

## 运行和增加回归测试

[测试总入口](../jre/src/tomato/test/Test.java) 依次调用各个 Java 用例。[Result.report](../jre/src/tomato/test/Result.java) 使用 `System.out.println` 在标准输出中逐行打印测试状态，例如 `tomato/test/Test99 passed`。以下命令列出失败项并汇总结果。

```sh
mkdir -p target
cargo run --locked -- tomato/test/Test > target/java-tests.log
LC_ALL=C awk '
  /^tomato\/test\/[^ ]+ passed$/ { passed++ }
  /^tomato\/test\/[^ ]+ failed$/ { failed++; print }
  END { printf "%d passed, %d failed\n", passed, failed }
' target/java-tests.log
```

当前实测 **1565 条结果，1565 通过，0 失败**。其中 [ComparisonMatrixTest](../jre/src/tomato/test/ComparisonMatrixTest.java) 记录 328 组输入，[RegexMatrixTest](../jre/src/tomato/test/RegexMatrixTest.java) 记录 14 种规则与 14 个输入的 196 个组合，[TypeMatrixTest](../jre/src/tomato/test/TypeMatrixTest.java) 检查 14 个值和 14 种目标类型的 196 个组合。[ReflectArrayMatrixTest](../jre/src/tomato/test/ReflectArrayMatrixTest.java) 用 16 种元素类型和 25 组维度检查反射创建的数组，包括零长度、负长度和元素本身为数组的情况。同一个类名出现多次，代表该类返回了多次测试结果。单个用例失败时程序仍可能以 0 退出，请同时核对结果总数和失败数。

[ObjectStreamTest](../jre/src/tomato/test/ObjectStreamTest.java) 用显式声明了 `serialVersionUID` 的类检查 Java 序列化，覆盖父类构造器、`transient` 字段、引用身份、循环引用、集合、流重置和错误流头。可单独运行 `./bin/tomato tomato/test/ObjectStreamTest`。仓库自带的 Windows 运行库缺少计算默认序列号所需的 SHA 提供者，下方数组和默认序列号的差分测试需要[完整的 Java 8 类库](usage.md#完整的-java-8-类库)。

[JdkRuntimeTest](../jre/src/tomato/test/JdkRuntimeTest.java) 检查子线程继承变量、两个线程同时调用 `ConcurrentHashMap.merge`、`Random.ints`、UTF-16BE 编码、反射数组类型拓宽和构造器异常包装。

[MethodDispatchTest](../jre/src/tomato/test/MethodDispatchTest.java) 覆盖跨包重写、多层继承、接口默认方法和访问权限。父类的包级方法不会被其他包的同名方法直接重写。如果同包的中间类将其重写为 `public`，跨包子类就能继续重写它。运行 `./bin/tomato tomato/test/MethodDispatchTest` 可单独查看这组结果。

用 [test_reports.py](../tests/test_reports.py) 可以检查控制台输出。脚本使用构建好的 `bin/tomato` 和 `bin/tomato-tests.jar`，先运行 `Test` 和旧入口 `Test0`，再逐个启动带有结果检查的独立测试，核对类名和状态行数。两个总入口出现额外的标准输出时，脚本也会报错。默认检查 207 个独立入口，增加 `--loopback` 后还会检查六个需要本机端口的测试。

```sh
python3 tests/test_reports.py
```

常用类用例各有独立入口。可以用 `cargo run --locked -- tomato/test/BigDecimalTest` 单独检查金额舍入和科学计数法输出。其他例子包括 [HashMap 的哈希冲突](../jre/src/tomato/test/HashMapTest.java)、[内存流的读写和 EOF 异常](../jre/src/tomato/test/DataStreamTest.java)、[对象浅拷贝](../jre/src/tomato/test/ObjectCloneTest.java)和[浮点特殊值](../jre/src/tomato/test/MathSpecialValuesTest.java)。

[文件测试](../jre/src/tomato/test/FileTest.java) 在系统临时目录中独占创建文件，测试结束时删除。运行时需要临时目录的写权限。普通回归不监听端口。

### 新增用例

测试结果由 Java 代码显式报告。`ireturn` 只传递返回值，普通方法即使返回相同的整数也不会触发打印。统一入口用 `Result.report` 打印每次调用的结果。独立入口可以用 `Result.check`，失败时先打印 `failed`，再抛出 `AssertionError`。

1. 在 `jre/src/tomato/test/` 下新建类，让 `test()` 返回 [Result.SUCCESS 或 Result.FAILED](../jre/src/tomato/test/Result.java)。
2. 在 [Test.java](../jre/src/tomato/test/Test.java) 中注册调用，例如 `report(99, new Test99().test());` 或 `reportTest("NullArrayAccess", NullArrayAccessTest.test());`。独立入口可参考 [BigDecimalTest.main](../jre/src/tomato/test/BigDecimalTest.java) 中的 `Result.check("BigDecimalTest", test());`。
3. 重新编译 Java 部分，先单独运行新用例，再跑总入口，对比原有用例的结果。

Rust 侧还可以直接构造常量池和栈帧，验证普通 Java 源码不容易表达的字节码场景。

```sh
cargo test --locked
cargo test --locked --release
```

Rust 测试共 **139 条，全部通过**。[指令边界测试](../tests/invalid_bytecode.rs) 检查空栈、Native 参数、未初始化的局部变量、宽类型槽被覆盖和不完整的跳转表。[类文件解析测试](../src/classloader/class_loader.rs) 覆盖空类在每个字节位置被截断、常量池索引错误和异常表越界。[数组指令测试](../tests/array_bytecode.rs) 覆盖截断指令、无效常量池索引、操作数不足，以及 8 组数组读写指令与 9 种元素类型的组合。[共享运行时测试](../tests/shared_runtime.rs) 用两个 Rust 线程验证独立栈和共享数组，并检查类注册表写锁被占用时，栈指令和数组访问仍能执行。[动态调用测试](../tests/invokedynamic.rs) 检查保留字节、截断的引导方法参数和每个调用点独立缓存链接错误的行为。其他集成测试覆盖[字段描述符](../tests/field_descriptor.rs)、[常量池索引宽度](../tests/ldc.rs)、[操作数栈的槽位宽度](../tests/operand_stack.rs)和[宽指令及长跳转](../tests/wide.rs)。

## Native 清单与 Unsafe 测试

```sh
python3 tests/native_inventory.py
python3 tests/unsafe.py
```

[清单脚本](../tests/native_inventory.py) 优先读取 `bin/lib/rt.jar`，缺少时使用 `jre/lib/rt.jar`。可用 `--jar` 指定其他 Java 8 类库。`target/native-inventory.csv` 按类名、方法名和描述符列出 Native 声明，标记为精确匹配、通配匹配或未匹配。脚本静态扫描 Rust 分派表，匹配结果不能证明行为正确。

[Unsafe 测试](../tests/unsafe.py) 将同一份 Java 8 字节码交给 OpenJDK 17 和 Tomato 的 `-Xint`、`-Xjit`、`-Xjit-tiered` 执行。Java 8 的三个监视器方法和 `defineClass` 在 Tomato 上单独断言。越界、失败扩容和引用槽保护由 [Rust 测试](../src/native/sun/misc/unsafe.rs) 检查，避免在 OpenJDK 中执行非法内存访问。

可选的 `python3 tests/unsafe.py --fastjson ruoyi-admin.jar` 只提取包中的 Fastjson2，比较中文 JSON 序列化结果。也可以用 `--fastjson` 直接指定 Fastjson2 JAR，重复该参数可测试多个版本。

## 并发执行与 Full GC

```sh
cargo build --release --locked
python3 tests/concurrency/run.py --rounds 11
```

[测试脚本](../tests/concurrency/run.py) 用 JDK 17 将 [ConcurrentProbe](../tests/concurrency/ConcurrentProbe.java) 编译成 Java 8 字节码，分别用 1、2、4、8 个工作线程对比 OpenJDK、Tomato 解释器、普通 JIT 和分层 JIT 的输出。Tomato 使用 512 KiB 堆。每次运行都要触发 Full GC，普通 JIT 模式还要确认工作线程的写入方法执行过机器码。测试覆盖类初始化成功与失败、静态初始化期间等待、volatile 发布、原子更新和相邻数组元素写入。

用 `./test.sh --only concurrency concurrent-gc unsafe` 对照 OpenJDK。两个 GC 各用 4 MiB 堆运行 6 个程序，覆盖 26 个场景。每个程序分别在解释器、普通 JIT、分层 JIT 下运行。分层模式使用 `-Xjit-sync`，检查静态 `volatile` 写入和对象发布在机器码中完成。

- [MemoryModelProbe](../tests/concurrency/MemoryModelProbe.java) 和 [InitializationProbe](../tests/concurrency/InitializationProbe.java) 检查字段可见性、同步方法、类初始化竞争和失败。
- [SynchronizationProbe](../tests/concurrency/SynchronizationProbe.java) 检查启动、终止、中断、等待集和多个 `volatile` 变量的读写顺序。
- [PublicationProbe](../tests/concurrency/PublicationProbe.java) 检查构造器抛异常、反射写入、原子类和标准流替换。
- [FinalizationProbe](../tests/concurrency/FinalizationProbe.java) 检查终结时可见的构造器写入、队列中的循环图、复活与虚引用、克隆和构造失败。
- [RacyAccessProbe](../tests/concurrency/RacyAccessProbe.java) 检查默认值、循环依赖、相邻字节和宽字段。另用 [UnsafeProbe](../tests/unsafe/UnsafeProbe.java) 检查 Unsafe 与普通字节码混用时的可见性。

运行 `./test.sh --only concurrency` 也会执行 [ReferenceProbe](../tests/concurrency/ReferenceProbe.java)。它核对 1,000 个弱引用、虚引用入队、循环引用、强引用存活、`WeakHashMap` 和软引用在堆压力下的行为。直接内存用例保留一个可读的缓冲区视图，在 16 MiB 限额下连续分配 64 个 1 MiB 缓冲区，全程由 JDK 请求回收。

CI 使用 `--rounds 0` 只检查正确性。用 `--benchmark-only` 和 `--tomato 路径` 可以单独测试其他版本的吞吐量。预热后，每个线程在自己的数据上循环 160 万次，每次递增一个实例字段和一个数组元素。从统一唤醒到全部线程退出计时，用多轮耗时的中位数计算吞吐量。这个结果只反映这组写入操作的速度，不能用来推算启动和 Web 接口耗时。

运行 `./test.sh --only concurrent-gc` 验证[跨块数组](../tests/concurrency/FragmentationProbe.java)和[跨线程对象图](../tests/concurrency/ConcurrentGcProbe.java)。运行 `./test.sh --only bench-gc` 对比两种收集器下的[工作线程采样间隔](runtime.md#并发-gc)。

并发回归还会在回收期间创建并等待 32 个短命线程，检查各线程栈上的循环引用。[恢复测试](../tests/concurrency/GcRecoveryProbe.java)在三种模式下各用 1 MiB 堆触发 100 次 `OutOfMemoryError`，每次都检查旧数据并重新分配。[收集器故障测试](../src/memory/gc.rs)在子进程中分别让两种 GC 的工作线程出错，检查诊断信息和退出码。

单独运行 `./test.sh --only gc-stress` 可追加 30 分钟[并发分配测试](../tests/concurrency/GcStress.java)。8 个线程在 8 MiB 堆中交换循环引用，程序每两秒检查所有线程的进度，工作期间由分配触发回收。下列两个专项也在 CI 中运行。

```sh
python3 -B tests/classloader/run.py --concurrent-gc --tomato bin/tomato
python3 -B tests/jit.py --concurrent-gc --tomato bin/tomato
```


## 与 OpenJDK 做差分测试

在项目根目录运行 [tests/differential.py](../tests/differential.py)。需要 Python 3、Cargo 和 JDK，已用 OpenJDK 17 验证。请先[安装配套的 Java 8 类库](usage.md#完整的-java-8-类库)。脚本优先使用 `TOMATO_JAVA8_HOME` 指定的类库，未设置时沿用 `bin/lib/` 中已安装的 Java 8 类库。

```sh
python3 tests/differential.py
```

脚本先构建 Tomato，再在临时目录里编译一次 Java 8 字节码。OpenJDK 用自己的标准库运行测试类，Tomato 使用项目的运行库。两边从同一份 JAR 读取测试类，脚本按标识逐项比较输出。也可以用 `--tomato target/release/tomato` 指定已构建的程序。每个程序每组默认限时 30 秒，可用 `--timeout 60` 调整。

| 组别 | 比较内容 | 当前项数 |
|---|---|---:|
| ComparisonMatrixTest | 每对输入的六种关系运算结果，覆盖整数边界、正负零、无穷和 NaN | 328 |
| RegexMatrixTest | Matcher.reset 后的完整匹配结果，覆盖 Unicode、回溯引用、换行与零长度输入 | 196 |
| TypeMatrixTest | 强转、instanceof、反射类型检查，覆盖接口和多维数组 | 196 |
| ReflectArrayMatrixTest | 比较反射创建的数组类名或异常类型，检查每层长度、各行独立性和默认值 | 400 |
| [ArithmeticProbe](../tests/java/ArithmeticProbe.java) | int 和 long 的四则运算、取余、位运算和移位的实际值 | 220 |
| [RuntimeApiProbe](../tests/java/RuntimeApiProbe.java) | `SecureRandom` 首次调用、原子整数、引用和数组、锁重入、字符编码、字节序、CRC32、时区和货币、类加载器、资源读取、构造器、文件与目录、RuntimeMXBean、静态常量和受检异常 | 34 |
| [NetworkProbe](../tests/java/NetworkProbe.java) | 网卡枚举和按名称查询、IPv4、IPv6、localhost、未解析的地址、库命名、线程组、Socket 选项和非法状态 | 17 |
| [AnnotationProbe](../tests/java/AnnotationProbe.java) | 类、方法、参数和类型使用注解，默认值、代理、内部类与包对象 | 12 |
| [NioProbe](../tests/java/NioProbe.java) | 400 组路径组合，以及目录遍历与权限、文件复制、多缓冲区读写、定位和截断等操作 | 421 |
| [ObjectStreamProbe](../tests/java/ObjectStreamProbe.java) | 比较有无静态初始化方法的类、浮点数组和双精度数组的序列化字节，核对不可序列化对象抛出的异常 | 5 |
| [ZipProbe](../tests/java/ZipProbe.java) | 分块压缩与解压，覆盖空输入、压缩级别、原始 DEFLATE 流及异常 | 31 |
| [MainProbe](../tests/java/MainProbe.java) | 入口校验、继承和 native main、静态初始化异常及等待主线程退出 | 12 |
| [JarProbe](../tests/launcher/JarProbe.java) | 从单独的应用 JAR 启动，检查类加载器、测试包隔离、清单、参数、资源、内部类和 JarFile 读取 | 14 |
| InvalidBytecode | 构造同时标记为 `final` 和 `volatile` 的字段、损坏的类文件、截断指令、错误的局部变量和 Native 调用，比较两边的 `ClassFormatError` 或 `VerifyError` 及退出码 | 31 |
| [VerifyProbe](../tests/differential.py) | 对照 OpenJDK 和 Tomato 三种模式，覆盖未调用的方法、分支合流、栈映射、未初始化对象、异常处理器和 Java 加载器捕获 `VerifyError` | 65 |
| [LinkageProbe](../tests/differential.py) | 对照 OpenJDK 和 Tomato 三种模式，检查类名、父类与接口的访问权限、继承 final 类、类和接口互换、接口循环继承 | 11 |
| [StringProbe](../tests/java/StringProbe.java) | UTF-16 码元、大小写转换、对象身份、哈希、查找和越界 | 34 |
| [InvokeProbe](../tests/java/InvokeProbe.java) | 接口分派、类初始化失败和 Native 调用 | 14 |
| [AccessProbe](../tests/launcher/access/AccessProbe.java) | 用旧版库编译调用方，再替换为收紧权限的新版库，核对字段、方法、反射分派、异常和类初始化 | 55 |
| [OperandProbe](../tests/launcher/OperandProbe.java) | 对照窄整数截断、字段和方法返回类型、接口参数槽数、接口声明和实现缺失时的错误 | 17 |
| RegressionProbe | 从 Test.java 中提取直接调用的无参静态 int 测试，检查两边的返回码 | 292 |
| WideProbe | 临时生成超过 255 个局部变量和超过 32 KiB 跳转距离的方法，检查返回值 | 3 |
| [StandardStreamsProbe](../tests/java/StandardStreamsProbe.java) | UTF-8 输入、对象输出、错误流和格式化，检查是否存在多余输出 | 4 |
| [UncaughtProbe](../tests/java/UncaughtProbe.java) | 对比未捕获异常的整段堆栈，包含原因链和 suppressed 异常 | 1 |

这 **2413 项** 与统一入口有重叠，不能相加。遇到缺失或重复的输出、执行超时、异常退出或结果不同，脚本以非零状态退出。比如 `cmp/float/4/5` 表示比较浮点输入数组中下标为 4 和 5 的两个值。

如果本机有 Gson 2.9.0，可以再运行 [Gson 差分用例](../tests/gson)。脚本仅将 Gson 的类加入临时 JAR，默认测试不依赖 Gson。额外 5 项覆盖流式读写、包含私有字段、数组和嵌套对象的 JSON 往返，以及非法字段值，共 **2418 项**。

```sh
python3 tests/differential.py --gson "$HOME/.m2/repository/com/google/code/gson/gson/2.9.0/gson-2.9.0.jar"
```

## 框架测试

### 复测 25 个框架用例

先按[运行库说明](usage.md#完整的-java-8-类库)配齐 Java 8 类库。JCE 用例需要加密提供者，Apache HttpClient 和 OkHttp 在发送明文请求前也会初始化 TLS 组件。以下命令在项目根目录执行。

```sh
cargo build --release --locked --bin tomato

# 首次运行时，从 Maven Central 下载本地缺少的依赖
python3 tests/frameworks/run.py --tomato target/release/tomato --download

# 依赖已缓存后，可离线复测指定组
python3 tests/frameworks/run.py --tomato target/release/tomato --group Json Excel
```

每项用例都要求两个进程正常退出，且标准输出逐行一致。日志保存在 `target/framework-results/`。详见[逐项结果与依赖说明](../tests/frameworks/README.md)。这 25 项独立于 `Test.java` 和差分测试，Spring IoC 由下面的差分命令单独运行。

### Redis 和 Jedis

[测试脚本](../tests/frameworks/redis_check.py) 在本机回环地址的临时端口启动独立 Redis，关闭持久化，结束时自动停止。先安装 `redis-server` 并构建 Tomato。实测环境为 Redis 8.8.0、Jedis 3.9.0 和完整的 Java 8 类库。

```sh
cargo build --release --locked --bin tomato
python3 -B tests/frameworks/redis_check.py --download
```

[RedisChecks](../tests/frameworks/RedisChecks.java) 共 16 项。前 8 项验证连通性、字符串、自动过期、哈希、EXEC、DISCARD、WATCH 冲突和两个虚拟机互读序列化对象。另 8 项验证连接复用、事务清理、JMX 注册、等待唤醒、断线重连、关闭、超时和恢复。JMX 仅验证注册和注销，直接读取连接池属性仍会失败。未验证 TLS 和集群。依赖已缓存时可省略 `--download`。联调见 [Spring Boot 接入 Redis](web.md#spring-boot-接入-redis)。

### Lettuce 和 Redisson

执行 `./test.sh --only lettuce redisson boot-nested-lettuce --download` 可验证两个客户端和 Spring Boot。[测试脚本](../tests/frameworks/redis_netty.py) 分开打包两套依赖，每个客户端启动一个独立的临时 Redis。OpenJDK 先写入数据，Tomato 的三种模式分别读取并校验。[Lettuce](../tests/frameworks/LettuceChecks.java) 验证同步、异步、响应式操作和事务。[Redisson](../tests/frameworks/RedissonChecks.java) 使用默认编解码器和小型连接池，验证计数、可重入锁和跨线程竞争。Spring Boot 嵌套包用 Lettuce 跑与 Jedis 相同的 38 项 HTTP、缓存和关闭检查。这些用例使用回环 IP，未覆盖外部 DNS、Redis TLS 和集群。

### MySQL JDBC 和 MyBatis

[测试脚本](../tests/frameworks/jdbc.py) 将 [Java 程序](../tests/frameworks/JdbcChecks.java)、[XML 映射](../tests/frameworks/ItemMapper.xml) 和依赖打进同一个临时 JAR，分别交给 OpenJDK 和 Tomato 执行。测试会实际连接 MySQL，核对查询结果和异常，再比较两边的通过记录。它独立于上面的 25 项测试。

Connector/J 初始化时会查找 GB18030，构建工具从完整的 Java 8 类库复制 `charsets.jar`。本次 MySQL 的 TLS 握手还需要椭圆曲线算法。构建时指定 Bouncy Castle 1.80 的 `bcprov-jdk18on` JAR，工具会复制到 `bin/lib/ext/`，并在 Tomato 的 `bin/lib/security/java.security` 副本中注册提供者。原 JDK 和应用代码都无需修改。重新指定 Java 8 安装目录时，请同时提供这两个变量。

```sh
TOMATO_JAVA8_HOME=/path/to/jdk8 \
TOMATO_BCPROV_JAR=/path/to/bcprov-jdk18on-1.80.jar ./build.sh
cargo build --release --locked --bin tomato

export DB_URL='jdbc:mysql://127.0.0.1:3306/demo?useUnicode=true&characterEncoding=UTF-8&serverTimezone=Asia/Shanghai&sslMode=REQUIRED'
export DB_USERNAME=demo
python3 tests/frameworks/jdbc.py --download
```

将示例库名和用户名换成自己的。终端会提示输入密码，也可通过环境变量 `DB_PASSWORD` 传入。`--download` 只下载本机缺少的 JDBC、Protobuf 和 MyBatis 依赖。默认只查询常量与连接状态，每个库 13 项，包含 MyBatis 的 3 项。可用 `VIEW_DB_URL` 指定第二个只读测试地址，两者共用账号。

在独立测试库上运行 `python3 tests/frameworks/jdbc.py --transactions`，会给 `DB_URL` 增加批量插入、回滚和提交 3 项，共 16 项。账号需要创建临时表的权限。数据只写入当前连接的 InnoDB 临时表，`VIEW_DB_URL` 始终只跑只读检查。

MyBatis 会通过 `MethodHandles.lookup().findVirtual` 探测 Java 8 没有的 `Class.isRecord()`。Tomato 已能让这类查找抛出 `NoSuchMethodException`，还不能为已存在的方法创建通用的可调用句柄。这次使用已有 JDBC 连接，未测试连接池或 Spring 与 MyBatis 的集成。

### 运行 Spring IoC

Tomato 可以运行 Spring Framework 5.3.39 的编程式和注解式 IoC 示例。[SpringProbe](../tests/spring/SpringProbe.java) 先验证构造器注入与生命周期，再显式注册配置类，检查私有字段注入和配置增强后的单例行为。

```java
try (AnnotationConfigApplicationContext context =
         new AnnotationConfigApplicationContext(AppConfig.class)) {
    Repository repo = context.getBean(Repository.class);
    UserService service = context.getBean(UserService.class);
    check("autowired", service.repository == repo);
    check("hello", "hello tomato".equals(service.hello()));
    check("configuration", context.getBean(AppConfig.class).repository() == repo);
}
```

在项目根目录执行以下命令。如果已有这六个 JAR，直接把所在目录传给 `--spring` 即可。

```sh
mkdir -p target/spring-5.3.39
for module in core jcl beans aop expression context; do
  jar="spring-$module-5.3.39.jar"
  curl -fsSL "https://repo.maven.apache.org/maven2/org/springframework/spring-$module/5.3.39/$jar" \
    -o "target/spring-5.3.39/$jar"
done
python3 tests/differential.py --spring target/spring-5.3.39
```

脚本把 Spring 类和 `META-INF/spring.factories` 加入临时的 `tomato-tests.jar`，不会覆盖 `bin/` 下的运行库。`SpringProbe: 13 matched` 表示 13 项都与 OpenJDK 一致。加上默认用例共 **2426 项**，同时传入 `--gson` 时共 **2431 项**。

运行时生成的代理类按定义它的加载器登记。测试使用默认的 `@Configuration`，由 Spring 通过 CGLIB 增强配置类。直接调用配置对象的 `@Bean` 方法也会返回容器里的单例。这 13 项只覆盖 IoC 场景，未验证通用 AOP。组件扫描和 Web 启动见[运行 Spring Boot Web](web.md#运行-spring-boot-web)。非 Web 应用还单独验证过读取 `application.properties` 和执行 `CommandLineRunner`。
