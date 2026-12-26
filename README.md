# Tomato

简体中文 | [English](README.en.md)

Tomato 是我用 Rust 写的 Java 8 虚拟机。它直接执行原版 Java 8 类库的字节码，自己管理线程、堆和垃圾回收。默认逐条解释执行，也可以开启[分层 JIT](#开启-jit)，让热点方法和循环在运行中切换到机器码。

**Tomato 能启动 [Spring Boot 2.7.18](#运行-spring-boot-web) 和[若依 4.8.4](#若依-ruoyi-支持情况)。** 订单示例验证了 Tomato 和 OpenJDK 上的两个服务可以互读订单、共享 Redis 缓存并使缓存失效。在若依的[一小时稳定性测试](#若依一小时稳定性测试)中，42,041 次请求全部通过校验，包括 116 轮公告增删改查。

可以先[跑两个线程](#快速运行)，再用同一个例子[开启 JIT](#开启-jit)。默认的 Full GC 会暂停所有 Java 工作线程，选用[并发 GC](#选择垃圾收集器)后，工作线程可以在回收期间继续执行。两种模式的延迟和开销见[性能实测](#性能概览)。

## 为什么要自己写一个 JVM？

**为了面试找工作。**

我是个 Java 程序员。第一次写 JVM 用的是 C，当时连指针都没怎么弄明白，就要自己管内存，最后写崩了。

后来换 Rust 重写。第一版我用 `HashMap` 模拟 JVM 的堆。嫌它慢，又折腾出了一块连续内存，自己算字段偏移，自己管对象地址。

如果面试官问我“执行一条 `new` 指令时，JVM 做了什么？”，我希望能顺着自己写的代码，讲清楚类什么时候初始化、对象在堆上怎么分配、对象引用又是怎么压入操作数栈的。

## 从哪里开始

| 想看什么 | 可以从这里开始 |
| --- | --- |
| 字节码和异常 | [跟踪一次异常跳转](docs/runtime.md#跟踪一次异常跳转)，看 `1 / 0` 怎样进入 `catch` |
| 类加载和验证 | 看[验证器](docs/runtime.md#什么时候检查字节码)如何检查未调用的方法，了解[为什么两个同名类不能互相强转](docs/runtime.md#为什么两个同名类不能互相强转) |
| 递归和栈溢出 | [捕获栈溢出后继续递归](docs/runtime.md#捕获栈溢出后继续递归)，看栈帧如何释放、同步锁何时解开 |
| Lambda 和方法引用 | [跟踪一次 Lambda 调用](docs/runtime.md#跟踪一次-lambda-调用)，看 `invokedynamic` 如何保存捕获变量 |
| 多线程 | [运行多线程示例](docs/runtime.md#运行多线程示例)，看操作系统线程如何执行 Java 代码、竞争对象锁 |
| Java 内存模型（JMM） | [读到新序号后，为什么也能读到对应的数据？](#java-内存模型与对象终结) |
| 内存管理 | [用 32 MiB 堆保留 100 万个对象](#百万对象的内存占用)，或[对比 Full GC 和并发 GC](#选择垃圾收集器) |
| 网络和标准库 | [在本机验证 HTTP](docs/runtime.md#在本机验证-http)，用浏览器或 curl 访问 Java 返回的中文页面 |
| Spring Web | [运行 Spring Boot Web](#运行-spring-boot-web)，用独立 HTTP 客户端访问内嵌 Tomcat |
| 若依 RuoYi | [查看若依支持情况](#若依-ruoyi-支持情况)，看如何启动若依后台和验证登录页 |
| Spring 容器 | [运行 Spring IoC](docs/testing.md#运行-spring-ioc)，验证构造器注入、`@Configuration`、`@Bean` 和 `@Autowired` |
| 数据库 | [MySQL JDBC 和 MyBatis](docs/testing.md#mysql-jdbc-和-mybatis)，验证 TLS、事务、Mapper 代理、XML 映射和动态 SQL |
| 常用框架 | [测过哪些框架和类库](#测过哪些框架和类库)，查看 Jackson、Fastjson2、OkHttp、Hutool、Apache POI 等的版本和实测范围 |
| 兼容性 | [与 OpenJDK 做差分测试](docs/testing.md#与-openjdk-做差分测试)，用同一份 Java 8 字节码比较执行结果 |
| 性能 | [查看 54 项基准的结果与复测命令](#性能概览)，或回顾[早期解释器优化](docs/benchmarks.md#运行性能基准) |
| 运行时实现 | [从字段写入看堆布局、方法查找和类初始化](docs/runtime.md#运行时怎么组织) |
| 回归测试 | 用 [`./test.sh` 批量验证](docs/testing.md#批量验证)，或[增加用例](docs/testing.md#新增用例) |
| 即时编译 | [开启 JIT](#开启-jit)，看[一次遍历如何减少重复检查](docs/jit.md#遍历时如何减少重复工作) |

## 快速运行

需要 rustup、JDK 17 和 Maven。[rust-toolchain.toml](rust-toolchain.toml) 指定 Rust 1.96.0、rustfmt 和 Clippy。仓库自带 Java 8 的 [rt.jar](jre/lib/rt.jar)，可以使用 JDK 17 编译 Java 8 字节码。以下命令已在 macOS 和 OpenJDK 17 上验证。

```sh
git clone https://gitee.com/dogqin/tomato.git
cd tomato
./build.sh
./bin/tomato tomato/test/ThreadCounterDemo
```

[ThreadCounterDemo](jre/src/tomato/test/ThreadCounterDemo.java) 启动两个线程，各调用 1000 次同一个实例的同步方法。主线程用 `join()` 等待它们结束，成功时会看到 `synchronized count=2000`。

[build.sh](build.sh) 把虚拟机、原版 Java 8 类库和独立的测试包放进 `bin/`。macOS 也可以在 Finder 中双击 [build.command](build.command)。Windows 用户可在项目根目录运行 [build.bat](build.bat)，然后执行 `bin\tomato.exe tomato/test/ThreadCounterDemo`。

需要优化版时，运行 `./build.sh --pgo`。脚本用[独立的 Java 程序](jre/tools/PgoTraining.java)收集运行数据，让 Rust 编译器据此重新编译 release 版。两次编译的程序都要与 OpenJDK 算出相同结果，才会安装到 `bin/tomato`。普通 `./build.sh` 仍安装调试版。

PGO 需要 `llvm-profdata`。脚本会查找 Rust 工具链、PATH 和 macOS 的 Xcode 命令行工具。缺少时可运行 `rustup component add llvm-tools`，也可以用 `LLVM_PROFDATA` 指定工具的完整路径。要测试刚安装的版本，运行 `python3 tests/benchmark/compare.py --tomato bin/tomato`。

构建完成后，在项目根目录运行以下命令。主类名用 `/` 分隔，虚拟机参数放在主类前面。

```sh
# 捕获除零异常
./bin/tomato tomato/test/TryCatchTest01

# 运行全部已注册的 Java 回归用例
./bin/tomato tomato/test/Test
```

省略主类时默认运行 `tomato/test/Test`。启动器保留环境中的 `RUST_LOG` 和 `RUST_BACKTRACE` 设置。需要查看运行耗时时可执行 `RUST_LOG=info ./bin/tomato tomato/test/ThreadCounterDemo`。

也可以运行带有 `Main-Class` 的 Java 8 应用 JAR。两种写法都将后续参数传给 `main(String[] args)`。

```sh
./bin/tomato -jar app.jar 番茄 "hello world"
./bin/tomato app.jar 番茄 "hello world"
```

启动器读取清单主段，支持续行。缺少 JAR 路径、无法打开文件或读不到主类声明时，启动器以状态码 2 退出。Tomato 从应用 JAR 加载业务类和依赖类。JDK 8 的资源查找可以使用清单的 `Class-Path`，例如让 Spring 从目录扫描组件。

**Spring Boot 2 嵌套 JAR**　遇到 `org.springframework.boot.loader.JarLauncher` 时，Tomato 读取 `Start-Class` 并直接调用应用的 `main`。[启动器](src/classloader/boot_jar.rs) 自动在私有临时目录展开 `BOOT-INF/classes` 和各个依赖 JAR，按 `BOOT-INF/classpath.idx` 排序，未指定时沿用包内顺序。依赖保持独立，原包不变。正常退出、启动失败和解包中途出错都会触发清理。强制终止仍可能留下临时文件。

**启动失败时**，先看标准错误。主类静态初始化失败会打印 Java 异常栈和原因链，退出码为 1。若 JVM 初始化时就耗尽了堆，错误中的 `heap` 和 `requested` 分别表示堆容量和本次申请的字节数。

**启动器的资源上限** 独立于 `-Xmx`。应用 JAR 的清单和 Boot 的 `classpath.idx` 各限 4 MiB。Boot 外层最多 10 万条目，展开到磁盘的应用文件与依赖 JAR 合计最多 2 GiB，依赖 JAR 内部合计最多 100 万条目。超限时以状态码 2 退出。这些限制只覆盖启动器处理的内容，仍应使用可信的应用包。

可选的同名 `<jar>.d/` 目录在类路径最前面，能覆盖类和资源，只使用可信目录。嵌套包启动时，由 Spring Boot 自己决定是否在后台预热。这个启动方式把解包后的类和依赖交给系统类加载器，仍未接入 Boot 专用的加载器和嵌套 URL 协议。

只改 Rust 时，用 `cargo run --locked -- tomato/test/Test` 编译并运行最新代码。修改 Java 源码后需要重新打包 `tomato-tests.jar`，可以重跑 `./build.sh`。

### 选择垃圾收集器

默认 Java 堆上限为 4 MiB，用 `-Xmx` 调整。收集器和 JIT 可以独立选择。下面用 256 KiB 的小堆让同一个[双线程测试](jre/src/tomato/test/FullGcThreadTest.java)频繁触发回收。

```sh
./bin/tomato -Xgc:full       -Xmx256k -verbose:gc tomato/test/FullGcThreadTest
./bin/tomato -Xgc:concurrent -Xmx256k -verbose:gc tomato/test/FullGcThreadTest
```

每次运行应看到两行 `tomato/test/FullGcThreadTest passed`。第一项检查等待中的线程醒来后还能读到原数组，第二项检查两个线程并发分配数组时的计算结果。`-verbose:gc` 会在标准错误中打印 `[Full GC #…]` 或 `[Concurrent GC #…]`。

| 模式 | Java 工作线程 | 回收后的空间 |
| --- | --- | --- |
| [Full GC](docs/runtime.md#full-gc)（默认，`-Xgc:full`） | 所有线程到达安全点后一起暂停，回收结束后恢复 | 把存活对象移到堆前部，空闲空间连成一片 |
| [并发 GC](docs/runtime.md#并发-gc)（`-Xgc:concurrent`） | 各线程分别提交栈里的引用后继续执行，后台线程同时标记和清扫 | 存活对象留在原地，合并相邻空闲块，必要时一个对象可以分散存放 |

并发 GC 的初始触发线是堆容量的 70%。标记期间，线程改写强引用时会把新旧引用都交给[收集器](src/memory/concurrent_gc.rs)，避免漏掉仍在使用的对象。并发模式不会自动切回 Full GC。调用 `System.gc()` 的线程会等待回收完成，申请不到空间的线程也可能等待。

堆空间不足时，Java 程序可以捕获 `OutOfMemoryError`，释放引用后重试。如果 [GC 工作线程](src/memory/gc.rs) 在回收时崩溃或通信中断，堆可能只更新了一部分。Tomato 会向标准错误输出诊断并以状态码 1 终止整个进程。嵌入 Rust 应用时也会终止宿主进程。

**空闲空间足够，却找不到一整块怎么办？** [碎片测试](tests/concurrency/FragmentationProbe.java)在 2 MiB 堆里创建 320 个 4 KiB 数组，隔一个释放一个，再申请一个 900 KiB 数组。一次实测中，[分配器](src/memory/free_list.rs)用 74 块空间装下了它。测试还检查了重叠复制、再次回收后的数据和相邻存活数组。实际块数取决于堆布局。

这种做法能复用空洞，物理地址仍然分散。[跨块访问](docs/runtime.md#分散的空闲空间)需要查段表，依赖连续地址的 JIT 指令会回到解释器执行。对齐和线程预留的空间也有成本。

### 开启 JIT

用分层 JIT 运行刚才的双线程示例，并打开编译日志。两个线程仍然调用同一个同步方法，最终结果应为 `synchronized count=2000`。`-verbose:jit` 会在编译入口首次执行时向标准错误输出日志。

```sh
./bin/tomato -Xjit-tiered -verbose:jit tomato/test/ThreadCounterDemo
```

虚拟机参数放在主类或 `-jar` 前面。选用一种执行模式即可。

| 参数 | 执行方式 | 默认热点阈值 | 每线程缓存入口数 |
| --- | --- | ---: | ---: |
| 不加参数或 `-Xint` | 解释执行，`-Xint` 优先于所有 JIT 选项 | — | — |
| `-Xjit` | 直接编译优化版，优先考虑执行速度 | 1,000 | 1,024 |
| `-Xjit-startup` | 降低首次编译开销，持续使用基础版 | 1,000 | 4,096 |
| `-Xjit-tiered` | 先生成基础版，持续执行的热点再升级到优化版 | 320 | 4,096 |

[编译器](src/jit/compiler.rs)把 Java 操作数栈上的值转换成虚拟寄存器，再由 Cranelift 生成机器码。即使方法只调用一次，长循环也能在中途切换到机器码，这叫栈上替换（OSR）。[分层编译](docs/jit.md#分层编译)时，Java 线程负责翻译字节码，后台线程负责生成和发布机器码。多个线程可以复用同一份编译结果。

可以用 `-Xjit-threshold=1000` 调整热点阈值，用 `-Xjit-cache-entries=2048` 调整缓存容量。缓存满时，CLOCK 算法优先保留近期复用过的入口。`-Xjit-stats` 在退出时报告编译与回退情况，`-Xjit-stats=500000` 每进入机器码 50 万次输出一次[累计统计](docs/jit.md#怎样看-jit-统计)。

如果热点方法依赖的类还在初始化，普通 JIT 和分层 JIT 会先让解释器继续执行。等这个方法再次达到热点阈值，编译器会检查类是否已就绪，再决定是否[重试编译](tests/jit/RetryProbe.java)。升级到优化版失败时，已有的基础版仍可继续运行。

### 一次遍历怎样执行

[集合基准](tests/benchmark/CollectionsBench.java)用下面的循环遍历一个 `List<Integer>`，返回值用来核对访问顺序和计算结果。

```java
int hash = 1;
for (int key : list) hash = 31 * hash + key;
return hash;
```

1. **找到实际调用的方法。** 解释器按常量池下标缓存解析结果。JIT 可以在同一个调用点内联最多两种接收者类型。无法继续内联时，可以调用已编译的方法，或在解释器执行完子方法后回到调用者的机器码。
2. **减少循环内的重复工作。** [循环优化](src/jit/compiler/loops.rs)先沿原路径执行。确认引用和长度在选定路径上保持不变后，后续迭代可以复用它们、[合并下标检查](src/jit/compiler/loops/bounds.rs)，并把未逃逸的小对象的部分 `int` 字段暂存在寄存器里。迭代器仍在堆上分配，元素仍逐个读取并检查类型。
3. **保留异常发生时的进度。** 如果遇到 `null`、类型变化或越界，先写回已完成的迭代，再从当前轮开头执行原代码。[回归测试](tests/jit/GuardProbe.java)用 `items[cursor.index++]` 检查出错时游标只增加一次。

这套优化根据指令和数据依赖选择路径。访问 `volatile` 实例字段或静态字段的方法暂不启用这项循环优化，所选路径也不能有外部调用、同步或共享写入。

JIT 面向 64 位 AArch64 和 x86-64，本地验证平台为 macOS arm64。它支持[字段和数组访问](src/jit/compiler/heap.rs)、部分[直接递归](src/jit/compiler/recursion.rs)、静态初始化中的热点循环、带异常表方法的正常路径和同步实例方法。锁竞争、静态同步方法和异常派发仍交给解释器。详见[从操作数栈到机器码](docs/jit.md)。

### 不使用 Maven 构建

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

### 为什么有两个 JAR？

Tomato 直接执行 Java 8 标准库的字节码。以 `Thread.start()` 为例，重复启动检查、线程组管理和 `join()` 都由 JDK 实现。遇到 `start0()` 这样的 Native 方法时，解释器才调用 [Rust 实现](src/native/native_thread.rs) 创建操作系统线程。

[类加载器](src/classloader/class_loader.rs) 在当前目录、`bin/` 和可执行文件所在目录查找运行文件。先查标准库，再按启动方式选择一个应用包。旧的 `rt-mod.jar` 不再参与加载。

应用可以使用 [自定义 ClassLoader](src/classloader/loader.rs) 或 `URLClassLoader` 加载插件。两个加载器各自定义同名类时，静态字段、初始化结果和类型身份互相独立。委派给同一个父加载器时可以共享接口。运行 `./test.sh --only classloader` 与 OpenJDK 对照。暂不支持类卸载。

| 文件 | 何时使用 |
| --- | --- |
| `rt.jar` | 默认使用仓库自带的 Java 8 标准库。装有配套的 `lib/rt.jar` 时优先使用后者 |
| `lib/jce.jar`、`lib/jsse.jar`、`lib/resources.jar` 和 `lib/ext/sunjce_provider.jar` | 按安装情况加载加密、TLS 和标准库资源 |
| `lib/charsets.jar` 和 `lib/ext/bcprov.jar` | 可选的扩展字符集和 Bouncy Castle 加密提供者 |
| `tomato-tests.jar` | 直接指定主类或省略主类时加载，包含 [Java 测试程序](jre/src/tomato/test) |
| `-jar app.jar` | 应用类、依赖和资源从 `app.jar` 读取，不需要 `tomato-tests.jar` |

[启动过程](src/runtime/vm.rs) 先注册主线程，让 `Thread.currentThread()` 在构造过程中就能返回它。随后调用 JDK 的 `ThreadGroup`、`Thread` 构造器，再执行 `System.initializeSystemClass()` 初始化系统属性和标准流，最后初始化系统类加载器并准备进入应用的 `main`。

[RuntimeData](jre/tools/RuntimeData.java) 在构建时把 JDK 的时区表和货币表放到 `bin/lib/`，将新版货币表转换为 Java 8 所需的 v2 格式。完整 JDK 的 XML 序列化资源来自 `lib/resources.jar`，缺少此包时才将编码表、实体表和默认输出属性补到 `tomato-tests.jar`。运行时 `java.home` 指向包含 `lib/` 的目录，部署时请一起复制 `lib/`。

仓库自带的 `rt.jar` 是 Windows 版，在 macOS 上可运行完整的 `tomato/test/Test`。它的 `WindowsFileSystem` 无法识别 Unix 工作目录。要在 macOS 上运行 NIO 差分测试、加密、HTTPS 和全部框架用例，请指定一套完整的 Linux 版 JDK 8 或 JRE 8 类库。构建仍使用本机 JDK，只读取指定目录里的类库和数据文件。

```sh
TOMATO_JAVA8_HOME=/path/to/jdk8 ./build.sh
```

构建工具会复制 JCE、SunJCE、`java.security` 和加密策略文件。若发行版包含 JSSE，还会把配套的 `rt.jar`、`jsse.jar`、`resources.jar`、证书库、时区表和货币表一同装到 `bin/lib/`。JSSE 调用的 JDK 内部 API 会随版本变化，因此同一次运行只使用一份 `rt.jar`。Tomato 仍负责执行 Java 字节码。

已在 macOS 上用 Amazon Corretto 8 的 Linux 版类库验证。可选文件不随仓库分发。后续构建会沿用已安装的文件。若要恢复仓库默认配置，可先将 `bin/lib/` 移到备份目录，取消设置 `TOMATO_JAVA8_HOME` 和 `TOMATO_BCPROV_JAR`，再运行 `./build.sh`。

如果改了 Java 代码却仍看到旧结果，检查项目根目录是否有旧的 `tomato-tests.jar` 遮住了 `bin/` 下的新文件。Cargo 只负责编译 Rust 部分。

## 运行 Spring Boot Web

[BootChecks.java](tests/frameworks/BootChecks.java) 用 `@SpringBootApplication` 启动内嵌 Tomcat 9.0.83。下面这个方法由 Spring MVC 5.3.39 调用，参数来自 HTTP 请求。

```java
@GetMapping("/hello")
public String hello(@RequestParam("name") String name) {
    return "Hello " + name;
}
```

### 自动验证

以下命令在 macOS 上验证过。构建使用本机 JDK 17、Maven 和 Rust，测试还需要 Python 3 和 curl。将第一行的路径换成解压后的 **Linux 版 JDK 8 或 JRE 8** 目录。Tomato 只读取其中的类库和数据文件，详见[运行库说明](#为什么有两个-jar)。已安装这套类库时可以跳过第一行。

```sh
TOMATO_JAVA8_HOME=/path/to/jdk8 ./build.sh
cargo build --release --locked --bin tomato
python3 -B tests/frameworks/boot.py --download
python3 -B tests/frameworks/boot.py --nested --download
```

[boot.py](tests/frameworks/boot.py) 从 Maven Central 补齐缺少的依赖，把应用、依赖和合并后的 `META-INF/spring.factories` 打进同一个临时 JAR。加上 `--nested` 后保留每个依赖 JAR，使用官方 Boot 2.7.18 启动器打包。脚本先用 OpenJDK 运行，再用 Tomato 运行，两边的堆上限都设为 128 MiB。依赖已缓存时可以省略 `--download`。

要连续检查 100 次启动，运行 `python3 -B tests/frameworks/boot.py --nested --cold-starts 100`。脚本先用 OpenJDK 验证一次，再逐次启动新的 Tomato 进程，使用分层 JIT。本机 100 轮全部正常关闭，Tomato 处理的 1,200 次 HTTP 请求都返回了预期结果。

默认使用内存存储和本地缓存。Python 客户端向每个服务发送 12 次请求，再检查应用关闭。[订单接口](tests/frameworks/OrderController.java) 覆盖 Jackson 解析 JSON、Service 注入、路径参数和 `@RestControllerAdvice` 异常处理。连续查两次同一订单时，`@Cacheable` 让查询方法只执行一次。删除后，`@CacheEvict` 清除缓存，再查必须返回 404。

```text
tomato
tomato/test/BootHttpTomato passed
tomato/test/BootHttpSpring passed
tomato/test/BootHttpAgain passed
tomato/test/BootBadJson passed
tomato/test/BootBadQuantity passed
tomato/test/BootCreate passed
tomato/test/BootFind passed
tomato/test/BootFindAgain passed
tomato/test/BootCacheHit passed
tomato/test/BootDelete passed
tomato/test/BootMissing passed
tomato/test/BootCacheEvict passed
tomato/test/BootClose passed
```

### Spring Boot 接入 Redis

安装 `redis-server` 后运行以下命令。脚本在本机回环地址上启动独立的临时 Redis，关闭持久化。

```sh
python3 -B tests/frameworks/boot.py --redis --download
./test.sh --only lettuce redisson boot-nested-lettuce --download
```

脚本同时启动两个启用 `redis` 配置的 Spring Boot 服务。第一条命令使用 Jedis。第二条命令单独测试 Lettuce 和 Redisson，再用 Lettuce 运行 Spring Boot 嵌套包。两种 Boot 配置都使用 Spring Data Redis 2.7.18。[RedisOrderStore](tests/frameworks/RedisOrderStore.java) 用 `StringRedisTemplate` 生成订单号，用 `RedisTemplate` 保存可序列化的订单。两个服务各跑 13 项检查，另外 12 项验证双向互读、跨进程缓存命中和删除后失效。结束时脚本关闭两个应用和临时 Redis。

### 用浏览器或 curl 访问

自动测试结束后会删除临时 JAR。想自己发请求，可以在项目根目录运行下面的命令，复用同一套打包逻辑生成 `target/boot-web.jar`。更新示例后需要重新打包。

```sh
PYTHONPATH=tests/frameworks python3 -B - <<'PYTHON'
from pathlib import Path
from tempfile import TemporaryDirectory
import boot

jars = [boot.dependency(name, download=True) for name in boot.JARS]
with TemporaryDirectory(dir="target") as work:
    boot.build(Path(work), jars).replace("target/boot-web.jar")
PYTHON

./target/release/tomato -Xmx128m -jar target/boot-web.jar
```

服务只监听 `127.0.0.1`。假设控制台打印 `PORT=58933`，在另一个终端执行下面的命令，把端口改成你看到的数字。也可以把地址粘贴到浏览器。

```sh
curl -i 'http://127.0.0.1:58933/hello?name=Tomato'
curl -i -H 'Content-Type: application/json' -d '{"product":"Tomato","quantity":3}' 'http://127.0.0.1:58933/orders'
curl -i 'http://127.0.0.1:58933/orders/1'
curl -i 'http://127.0.0.1:58933/orders/1'
curl -i 'http://127.0.0.1:58933/orders/reads'
```

刚启动的服务中，首笔订单的 ID 是 `1`。连续查询两次后，最后一条命令应返回 `{"reads":1}`。返回启动服务的终端，按回车关闭 Tomcat。看到 `tomato/test/BootClose passed` 表示应用上下文已关闭。

### 一次请求怎样进入 Controller

1. Tomcat 通过 `ServerSocketChannel` 接收连接。[Tomato 的 NIO 实现](src/native/native_channel.rs) 用宿主系统的 `poll` 等待网络事件。等待前，线程先把栈里的引用交给 GC，其他线程可以继续执行。
2. Tomcat 解析 HTTP 请求，交给 Spring MVC 的 `DispatcherServlet`。Spring MVC 匹配 `/hello`，把查询参数 `name` 传给上面的 `hello()`。
3. Tomato 执行方法的字节码，得到字符串。Spring MVC 把它写入响应，Tomcat 再通过网络通道发给客户端。

**已知限制**　普通 JAR 测试中曾遇到两次偶发启动失败，一次是 `SimpleFormatter` 在[类初始化时竞争锁](#当前边界)，另一次是 `ZoneInfoFile` 初始化失败。后者在随后 8 次冷启动中未复现，原因还未确认。

## 若依 RuoYi 支持情况

Tomato 已启动[若依（RuoYi）4.8.4](https://github.com/yangzongzhuan/RuoYi/tree/cb0a9123cb9a95ea0dc2755387b111e34b0ad905) （`springboot2` 分支）的 `RuoYiApplication`。实测 Spring 初始化了 Shiro、MyBatis 和 Druid，连接本机 MySQL，原版嵌套 JAR 启动的内嵌 Tomcat 在 8090 端口响应 `GET /login`，返回 HTTP 200 和若依登录表单。

另用同一份 Java 8 字节码在 Tomato 和 OpenJDK 17 上做了三项业务逻辑对照测试，以下三项均通过。

| 测试方法 | 验证内容 |
| --- | --- |
| `SysMenuServiceImpl.getChildPerms()` | 传入顺序打乱的四个菜单，检查生成的三级菜单树及同级节点顺序 |
| `SysUser.isAdmin()` | 用户 ID 为 1 时返回 `true`，为 2 时返回 `false` |
| `AjaxResult` | 检查成功、警告和错误三种状态，确认成功响应的 `data` 保留了传入的菜单树 |

### 直接运行原版若依 JAR

先准备完整的 Java 8 类库和发布版 Tomato。以下示例假设同级目录的若依已完成 Maven 打包和建表，数据库配置在项目外的私有文件中。在 Tomato 根目录准备一次本地环境。已经有软链接和 `ruoyi-admin.jar.d/` 的机器可以跳过这一步。

```sh
ln -s ../RuoYi/ruoyi-admin/target/ruoyi-admin.jar ruoyi-admin.jar
python3 -B tests/frameworks/ruoyi.py ruoyi-admin.jar --local-config ../RuoYi/.local/local.properties
```

之后按需选择一种启动方式。

```sh
./bin/tomato -Xmx512m -jar ruoyi-admin.jar
./bin/tomato -Xjit -Xmx512m -jar ruoyi-admin.jar
./bin/tomato -Xjit-startup -Xmx512m -jar ruoyi-admin.jar
./bin/tomato -Xjit-tiered -Xmx512m -jar ruoyi-admin.jar
```

要在若依上试用[并发 GC](#选择垃圾收集器)，可运行 `./bin/tomato -Xjit-tiered -Xgc:concurrent -Xmx512m -verbose:gc -jar ruoyi-admin.jar`。下方的启动计时来自早期分层 JIT 测试，未启用并发 GC。

看到 `若依启动成功` 后访问[登录页](http://127.0.0.1:8090/login)。本地测试中，演示账号通过验证码登录后，成功打开了首页、用户管理、角色管理和部门管理页面。勾选“记住我”后，移除会话 Cookie 仍能打开当前账号的首页。用户、角色、部门和菜单列表通过了只读查询检查。测试只覆盖了部分功能。

[准备脚本](tests/frameworks/ruoyi.py)保留原始 JAR，在旁边的目录中设置回环端口、日志路径和 Ehcache 内存缓存，并放入[验证码控制器](tests/frameworks/ruoyi/TomatoCaptchaController.java)。本机 JDK 在准备时生成字形，运行时 Tomato 绘制 PNG，若依和 Shiro 仍负责出题和校验。这个适配器只用于本地演示，Tomato 的原生 AWT 绘图功能仍不完整。

服务运行时，可用 `python3 -B tests/frameworks/ruoyi/check.py --port 8090` 检查验证码图片格式、刷新与缓存策略，不提交登录表单。

### 若依一小时稳定性测试

一个 Tomato 进程连续运行若依 4.8.4 一小时，**42,041 次请求全部通过 HTTP 状态和业务结果校验**。测试覆盖登录、用户、角色、部门、菜单和公告查询。每轮公告写入都在新增和修改后读回内容，删除后再确认查不到。测试库记录了新增、修改、删除各 116 次，结束时没有残留测试公告。

在 macOS ARM64 上，Tomato、独立的 MySQL 9.6 实例和压测客户端运行在同一台机器。Tomato 使用 `-Xjit-tiered -Xgc:concurrent -Xmx512m`。测试库使用若依样例数据，仅临时实例关闭了登录验证码。启动和预热不计入这一小时。

| 时间（分钟） | 登录会话 | 同时在途请求峰值 | 请求数 | P50 | P99 | 阶段末最近一次 GC 后的堆占用 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 0–15 | 10 | 4 | 4,521 | 43 ms | 83 ms | 153.5 MiB |
| 15–30 | 25 | 10 | 11,121 | 43 ms | 288 ms | 159.8 MiB |
| 30–45 | 50 | 21 | 21,892 | 40 ms | 542 ms | 170.6 MiB |
| 45–60 | 10 | 5 | 4,507 | 48 ms | 93 ms | 156.6 MiB |

每个会话使用同一测试账号独立登录，每次查询或整轮写入后等待 1.35 至 2.65 秒。表中延迟从客户端发出请求算到完成校验。降回 10 个会话后，P99 从 542 ms 回落到 93 ms。全程发生 53 次并发 GC，进程常驻内存（RSS）采样峰值为 1.47 GiB。

**慢请求集中在并发 GC 结束前。** 50 个会话阶段有 282 次请求超过 500 ms，其中 259 次（91.8%）在 GC 结束日志写入前两秒内发起。这个时间点按日志文件修改时间估算。仅凭时间重合无法确定 GC 暂停时长或延迟原因。此次单机测试未测最大吞吐量，也未覆盖长期运行和故障恢复。

### 启动和首张验证码分别要多久

[第一版分层 JIT 实测](docs/jit-redesign.md#第一版实测)在 macOS arm64 上使用同一个若依 JAR，堆上限为 512 MiB。每种模式只启动了一个进程，以下是当时的单次记录。

| 阶段 | 改造前 `-Xjit-startup` | 第一版 `-Xjit-tiered` |
| --- | ---: | ---: |
| 启动到成功日志 | 51.01 秒 | 35.85 秒 |
| 请求登录页 | 1.74 秒 | 1.25 秒 |
| 请求首张验证码 | 47.54 秒 | 27.81 秒 |
| 从启动到拿到首张验证码 | 100.29 秒 | 64.91 秒 |

首张验证码为什么慢？在分层 JIT 的这次测试中，`request.getSession()` 就用了 27.75 秒。首次创建会话会触发 Yauaa 加载浏览器识别规则。进程加载完规则后，另开会话请求三张验证码，分别用了 30、17 和 29 毫秒。

要在本机复测，先确保 8090 端口空闲，再运行 `python3 -B tests/frameworks/ruoyi/startup.py --mode Xjit-tiered`。[启动脚本](tests/frameworks/ruoyi/startup.py)会启动新进程，测量启动、登录页、首张验证码和同一会话刷新验证码的耗时，最后停止该进程。测量 `getSession()` 内部耗时需要额外的计时代码。

## 如何检查一次构建

在项目根目录运行 `./test.sh`。它会编译当前源码，依次验证 Rust、Java、OpenJDK 差分、JIT、并发、GC 和本机框架。单组失败后继续执行，最后返回非零退出码。报告和日志保存在 `target/test-results/` 下每次运行的独立目录中。

用 `./test.sh --list` 查看[分组和依赖](docs/testing.md#批量验证)，用 `./test.sh --only netty` 单独复查 Netty。默认不连接业务数据库或已有若依服务，也不计时跑性能基准。

本地使用已构建的 release 版运行 `./test.sh --tomato target/release/tomato`，28 组全部通过。下表汇总完整回归和后续专项复测的结果。各组有重叠，检查数量不能直接相加。

| 复测命令 | 本地结果与范围 |
| --- | --- |
| `./test.sh --only rust rust-release` | 调试版和发布版各通过 139 项 Rust 测试 |
| `./test.sh --only java` | `Test` 通过 1,565 项，`Test0` 通过 148 项。[独立程序](tests/test_reports.py)默认检查 207 个，批量脚本加上 6 个本机网络程序，共 213 个 |
| `./test.sh --only diff` | [OpenJDK 差分](docs/testing.md#与-openjdk-做差分测试)基础 2,413 项，本机另有 Gson 5 项、Spring IoC 13 项，共 2,431 项结果一致。需要完整的 Java 8 类库 |
| `./test.sh --only classloader` | [8 项检查](tests/classloader/LoaderProbe.java)在解释器、普通 JIT 和分层 JIT 下均与 OpenJDK 一致，覆盖父子委派、同名类隔离和并发加载 |
| `./test.sh --only concurrency` | 12 种线程数与执行模式组合、6 次引用测试、18 次[内存模型与类初始化测试](docs/runtime-hardening.md#验证范围)通过 |
| `./test.sh --only concurrent-gc` | 三种执行模式共通过 51 次运行，覆盖内存可见性、类初始化、[跨线程传递引用](tests/concurrency/ConcurrentGcProbe.java)、跨块数组、堆耗尽后恢复、引用队列和直接缓冲区 |

[JIT 专项测试](tests/jit.py)核对 JitProbe 的 227 行输出，并检查机器码确实执行过。[分层编译测试](tests/jit/TieredProbe.java)检查跨方法调用、GC、异常和缓存淘汰。[集合测试](tests/jit/CollectionProbe.java)覆盖虚方法分派、同步调用、扩容和循环中途切换到机器码。

### Java 内存模型与对象终结

[MemoryModelProbe](tests/concurrency/MemoryModelProbe.java) 用两个线程收发消息。发送方先写普通字段 `payload`，再写 `volatile` 字段 `sequence`。接收方读到本轮序号时，就能看到发送方在发布序号前写入的数据。读完后，接收方写回 `ack`，发送方等到确认才会覆盖这条消息。

[SynchronizationProbe](tests/concurrency/SynchronizationProbe.java) 检查了一个容易写错的时序。线程在 `wait()` 中被中断，另一线程仍持有对象锁。等待线程在重新拿到锁之前应保留中断标志，拿回锁并恢复原来的重入次数后，才清除标志并抛出 `InterruptedException`。

对象终结也涉及跨线程可见性。两种 GC 都通过 JDK 8 的引用队列把对象交给 `Finalizer` 线程，保证它能看到构造器写入的内容。[FinalizationProbe](tests/concurrency/FinalizationProbe.java) 暂时阻塞终结线程，让两个互相引用的对象排队，连续触发三次 GC，再检查对象是否完整。另一个对象在 `finalize()` 中把自己保存到静态字段，复活后再次失去引用也只会被自动终结一次。JVM 退出前不保证执行完所有回调。

在项目根目录复测并发、两种 GC、Unsafe 和 JIT 相关路径。

```sh
./test.sh --only concurrency concurrent-gc unsafe jit
```

常规回归覆盖 6 个程序、3 种执行模式（解释器、普通 JIT、分层 JIT）和 2 种 GC，共 36 次运行。另一次 macOS arm64 本机复测使用 4 MiB 堆，覆盖 26 个场景，含同步和异步分层编译，累计 **960 次运行**的断言结果与 OpenJDK 一致。[验证范围](docs/runtime-hardening.md#验证范围)列出了各程序的检查项。这些测试无法穷尽线程交错和 JMM 的全部因果性条件。

### 复现 CI

[Tomato CI](.github/workflows/ci.yml) 用 Corretto 8 提供运行库，用 JDK 17 编译并做差分对照。它还在两种 GC 下验证类加载和 JIT。要在本机复现，请准备 Python 3 和[构建工具](#快速运行)，将 `TOMATO_JAVA8_HOME` 指向完整的 JDK 8 目录，确保 `java` 和 `javac` 使用 JDK 17。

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

## 测过哪些框架和类库

在 macOS 上，Tomato 使用 Linux 版 Amazon Corretto 8 类库运行以下用例，并与 OpenJDK 17 比较结果。表中列出各组通过的检查。Spring Boot Web、Spring IoC、MySQL、Netty 和 Redis 测试分别运行，其他 5 组共 25 项由同一脚本运行。点击场景名称可查看测试代码。

| 场景 | 实测框架和类库 | 验证了什么 | 通过 |
| --- | --- | --- | ---: |
| [Spring Boot Web](tests/frameworks/BootChecks.java) | Spring Boot 2.7.18、Spring MVC 5.3.39、Tomcat 9.0.83、Jackson 2.17.2 | HTTP、JSON 订单、异常处理、缓存与关闭。见[复现步骤](#运行-spring-boot-web) | 每个虚拟机 13/13 |
| [Spring Boot 接入 Redis](tests/frameworks/RedisOrderStore.java) | Spring Data Redis 2.7.18 搭配 Jedis 3.9.0 或 Lettuce 6.3.2.RELEASE | 两边分别运行 Web 测试，双向互读序列化订单，验证跨进程缓存命中和失效 | 每种配置 38/38 |
| [Spring IoC](tests/spring/SpringProbe.java) | Spring Framework 5.3.39 | 构造器注入、`@Autowired`、`@Configuration`、`@Bean`、单例与原型作用域、初始化与销毁 | 13/13 |
| [MySQL JDBC](tests/frameworks/JdbcChecks.java) | MySQL Connector/J 8.3.0 | TLS、中文、预编译参数、金额、日期、空值、SQL 异常恢复、关闭连接，另在临时表验证批处理和事务 | 13/13 |
| [MyBatis](tests/frameworks/ItemMapper.xml) | MyBatis 3.5.16 | Mapper 接口代理、注解查询、XML 的 `resultMap` 和 `<choose>` 两个分支 | 3/3 |
| [Netty](tests/frameworks/NettyChecks.java) | Netty 4.1.109.Final | 缓冲区、编解码、定时任务、多连接、双端回显 | 每种模式 9/9 |
| [Lettuce](tests/frameworks/LettuceChecks.java) | Lettuce 6.3.2.RELEASE | 字符串、哈希、事务、异步命令、响应式读取 | 每种模式 8/8 |
| [Redisson](tests/frameworks/RedissonChecks.java) | Redisson 3.27.2 | 默认编解码器、Map、原子计数、锁重入和竞争 | 每种模式 9/9 |
| [Redis](docs/testing.md#redis-和-jedis) | Jedis 3.9.0、Redis 8.8.0 | 字符串、自动过期、哈希、事务、WATCH、连接池、断线重连、两个虚拟机互读 Java 对象 | 16/16 |
| [JSON](tests/frameworks/JsonChecks.java) | Gson 2.9.0、Jackson 2.17.2、Fastjson2 2.0.53、Hutool 5.8.38 | 含中文、换行和整数数组的对象序列化与反序列化，Jackson 流式解析 | 5/5 |
| [HTTP](tests/frameworks/NetChecks.java) | Apache HttpClient 4.5.13、HttpCore 4.4.13、OkHttp 3.14.9、Okio 1.17.5、Hutool 5.8.38 | 向本机服务发送 GET 请求，解析响应并核对中文正文 | 5/5 |
| [文件](tests/frameworks/FileChecks.java) | Apache Commons IO 2.15.0、Okio 1.17.5、Hutool 5.8.38 | UTF-8 文件读写、文件与流复制、路径规范化和扩展名提取 | 5/5 |
| [加解密与摘要](tests/frameworks/CryptoChecks.java) | Bouncy Castle 1.80、Java 8 JCE、Hutool 5.8.38、Apache Commons Codec 1.16.0 | 核对 AES-128 加密和解密结果、SHA-256 摘要 | 5/5 |
| [Excel](tests/frameworks/ExcelChecks.java) | Apache POI 5.2.5、JExcelAPI 2.6.12、Hutool 5.8.38 | 读写 XLS、XLSX，核对中文和数值单元格，解析 `AA42` 地址 | 5/5 |

Excel 组还让 OpenJDK 重新打开 Tomato 写出的 4 份工作簿，核对工作表名、中文和数值。HTTP 组只访问 `127.0.0.1`，TLS 握手和证书校验见[本机 HTTPS 测试](docs/runtime.md#本机-https-测试)。这些结果只覆盖表中操作，测试脚本会合并依赖到临时 JAR，未验证多 JAR 类路径。

[复测 25 个框架用例](docs/testing.md#复测-25-个框架用例) · [MySQL JDBC 和 MyBatis](docs/testing.md#mysql-jdbc-和-mybatis) · [Spring IoC](docs/testing.md#运行-spring-ioc)

## 性能概览

### 百万对象的内存占用

[Users.java](tests/benchmark/Users.java) 把 100 万个 `User` 放进同一个数组，调用 `System.gc()` 后逐个核对字段。把堆上限设为 **32 MiB**，旧版 `9293c523` 抛出 `OutOfMemoryError`。新版在默认解释器、普通 JIT、分层 JIT 搭配并发 GC 三种配置下都输出 `3499996500000`。

每个 `User` 有两个 `int`、一个 `long` 和一个指向共享字符串的引用。普通对象头从 8 字节缩到 4 字节。[类加载器](src/classloader/class_loader.rs)把一个 `int` 放在对象头后，`long` 正好从偏移量 8 开始。这个[实例布局](docs/runtime.md#运行时怎么组织)没有填充。对象仍按 8 字节对齐，其他字段组合可能留有空隙。引用数组的头部也从 12 字节缩到 8 字节，与基本类型数组一致。

| 指标 | 旧版 `9293c523` | 压缩后 | 节省 |
| --- | ---: | ---: | ---: |
| 单个 `User` | 32 B | 24 B | 25% |
| Full GC 后 Java 堆占用 | 34.47 MiB | 26.83 MiB | 22.1% |
| 进程峰值常驻内存（RSS） | 105.59 MiB | 74.61 MiB | 29.3% |

为了让两版都能跑完，表中实测使用 `-Xmx512m`。在 macOS arm64 上用 release 构建、默认解释器和 Full GC，交替运行两版各 5 次，取中位数。这组用例的进程 CPU 时间从 1.939 秒变为 1.962 秒。

进程峰值还包括 Java 堆外的辅助数据。[地址表](src/runtime/heap/address_map.rs)改为按需分页，每项从 8 字节降到 4 字节。每 8 字节堆空间对应的[宽度标记](src/memory/bitmap.rs)从 1 字节压缩到 1 位。

在项目根目录复测 32 MiB 堆的用例，改用 `-Xmx512m` 可查看表中的 Full GC 后堆占用。

```sh
cargo build --locked --release --bin tomato
mkdir -p target/users
javac --release 8 -d target/users tests/benchmark/Users.java
jar cfe target/users.jar Users -C target/users .
./target/release/tomato -Xmx32m -verbose:gc -jar target/users.jar
```

### 执行引擎和 JAR 索引占用多少内存

Tomato [按需创建解析缓存](src/classfile/class.rs)，同一方法的多个栈帧共享方法体。多个线程读取同一个 JAR 时，[共享只读目录索引](src/classloader/zip_reader.rs)，各自保留读取位置和缓冲区。

在 macOS arm64 上用 Spring Boot 2.7.18 的 [BootChecks](tests/frameworks/BootChecks.java) 对比这组优化前后的版本。两版都使用 `-Xjit-tiered -Xmx128m`，各预热一次，再交替启动各 6 次。表中是中位数，峰值 RSS 包含整个进程的驻留内存。

| 指标 | 优化前 `1ebbf6f1` | 优化后 `2eb41a1b` |
| --- | ---: | ---: |
| 进程峰值 RSS | 408.77 MiB | 305.59 MiB |
| Spring Boot 日志中的启动时间 | 3.928 秒 | 3.899 秒 |

这个样例的峰值 RSS 下降了 **25.2%**，启动时间基本持平。若依的启动和请求耗时见[单独测试](#启动和首张验证码分别要多久)。

### 回收期间工作线程要等多久

```sh
./test.sh --only concurrent-gc bench-gc
```

第一组检查并发回收的正确性。第二组用[同一个 Java 程序](tests/concurrency/GcLatency.java)对比两种收集器。32 MiB 堆中保留 12 万个 `int[1]`，主线程连续调用 20 次 `System.gc()`，另一个线程反复读取 `System.nanoTime()`，记录相邻两次读数的最大间隔。

| 指标（5 轮中位数） | Full GC | 并发 GC |
| --- | ---: | ---: |
| 工作线程每轮最长采样间隔 | 2.728 ms | 0.032 ms |
| 连续 20 次回收的观测时长 | 51.140 ms | 18.946 ms |

本机为 macOS arm64，使用 release 版、`-Xjit-tiered -Xjit-threshold=32`。[脚本](tests/concurrency/run.py)先为每种模式预热一轮，再交替启动进程。采样间隔包含系统调度和读时钟的开销，不能据此推算 GC 停顿上限或 Web 请求延迟。

**并发回收也有成本。** 另用[通用基准](tests/benchmark/Compare.java)和 [Gson](tests/benchmark/GsonBench.java) 补测 10 项任务，固定 `-Xjit-tiered -Xmx64m`，只切换收集器。两种模式轮换启动顺序，各跑 7 个进程。先对每个进程的 7 次采样取中位数，再对 7 个进程的结果取中位数。下表选取 4 项，单位为微秒/批。

| 每批任务 | Full GC | 并发 GC | 耗时变化 |
| --- | ---: | ---: | ---: |
| 整数运算 10 万次 | 96.57 | 96.68 | +0.11% |
| 创建 1 万个对象并读取字段 | 225.13 | 268.34 | +19.19% |
| `StringBuilder` 拼接 500 组数据并计算哈希 | 62.13 | 59.94 | −3.51% |
| Gson 解析 20 个 JSON 对象 | 92.20 | 108.55 | +17.73% |

并发 GC 下，Gson 的 7 个进程中位数分布在 96.81 至 212.85 微秒之间，对象分配有一轮达到 1,056.63 微秒。对分配密集的应用，建议同时测量工作线程停顿和处理同一批任务所需的时间。

### 单线程 JIT 与 OpenJDK

**此前对照的 54 项任务校验值全部一致。** [访问开销基准](tests/benchmark/AccessCost.java)后来新增的 4 项字段写入和更新测试未计入这组数据。 按每项 Tomato 耗时除以 OpenJDK 耗时，再等权取几何平均，普通 JIT 为 **10.51×**，分层 JIT 为 **10.37×**。和加入并发收集器前保存的上一轮标准脚本结果相比，分层 JIT 的每批耗时几何平均下降 0.03%，整体持平。两轮都使用默认 Full GC。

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

[分层 JIT](#开启-jit) 在整数键 `HashMap.put` 上比普通 JIT 耗时少约 20%，在字符串拼接上多约 50%。这些结果反映预热后的执行速度，应用启动和首次请求请看[若依实测](#启动和首张验证码分别要多久)。

### 如何复测

以下命令会构建 release 版，运行基础计时、GC 延迟、并发写入和五组单线程对照。要包含 Gson，请先准备 Gson 2.9.0，也可在命令末尾加 `--download` 下载缺少的依赖。

```sh
./test.sh --only bench-basic bench-gc bench-concurrency bench \
  bench-hashmap bench-access bench-generic bench-collections
```

[对照脚本](tests/benchmark/compare.py)在 64 MiB 堆上运行同一份 Java 8 字节码。Tomato 使用 Java 8 类库，OpenJDK 17.0.19 使用自带类库。脚本轮换启动 Tomato 解释器、普通 JIT、分层 JIT 和 OpenJDK 的解释、默认两种模式。每项每种模式各跑 3 个独立进程，每个进程先预热至少 350 毫秒，再采样 7 次取中位数，最后取 3 个进程的中位数。

- [通用任务](tests/benchmark/Compare.java)包含整数运算、方法调用、递归、数组、对象、字符串、集合和 [Gson 解析](tests/benchmark/GsonBench.java)，共 10 项。
- [字符串键 HashMap](tests/benchmark/HashMapBench.java)每批处理 4,096 个键，分开测查询、默认容量插入、预设容量插入和覆盖。键的哈希已计算，值已装箱。计时包含首次分配桶数组，逐键读回校验在计时结束后进行。
- [访问开销](tests/benchmark/AccessCost.java)比较局部变量、字段、getter 和数组读取，以及普通和 `volatile` 字段更新。[自定义类](tests/benchmark/GenericBench.java)另测链表查询、缓冲区写入和接口调用。
- [集合基准](tests/benchmark/CollectionsBench.java)覆盖 14 种集合的 33 项操作。每种集合单独启动 JVM，每批处理 4,096 个提前装箱的整数。插入计入扩容，Set 查询一半命中，队列每批入队、出队各 4,096 次。

只测 `ArrayList` 可运行 `python3 -B tests/benchmark/compare.py --tiered --collections ArrayList`。输出中的 `TomatoJIT` 和 `TieredJIT` 分别对应普通和分层 JIT，毫秒数乘以 1,000 得到微秒数。原始样本写入 `target/benchmark*-tiered.csv`。对比两个版本时，用 `--tomato` 分别指定已保存的可执行文件，每轮结束后另存 CSV，避免覆盖。早期解释器结果见[历史基准](docs/benchmarks.md#运行性能基准)。

## 当前边界

[运行时改造提案](docs/runtime-hardening.md)记录了堆原子访问的约束和 A/B 实验结果。可运行 `./test.sh --only bench-heap` 复测。[JIT 循环安全点](docs/jit.md#循环遇到-gc-怎么办)支持从保存的槽位中识别引用。单帧可以直接恢复机器码，内联或跨方法的多层现场先还原成 Java 栈帧。

[Unsafe](src/native/native_unsafe.rs) 支持八种基本类型和引用的字段与数组读写。普通读写可以按本机字节序跨基本类型数组元素访问，例如从 `byte[]` 读取 `short`。CAS 支持对齐的 `int`、`long` 和引用。堆外缓冲区使用 32 位虚拟地址，支持分配、扩缩容、复制和释放，总容量单独限制为 `-Xmx`。`monitorEnter` 等方法与 `synchronized` 共用监视器。Java 8 的 `defineAnonymousClass` 尚未实现。详见 [Native 清单和 Unsafe 测试](docs/testing.md#native-清单与-unsafe-测试)。

Tomato 面向 Java 8 字节码的学习和实验。支持按主类名或应用 JAR 启动。未绑定的 Native 方法会抛出 `UnsatisfiedLinkError`。暂未实现旧式 `jsr` / `ret` 子例程。

类注册前，[验证器](src/classloader/verifier/mod.rs) 会检查所有方法体，包括从未调用的方法。它检查指令边界、操作数栈和局部变量类型、构造方法调用、异常处理器及 Java 8 的 `StackMapTable`。类文件结构损坏可能触发 `ClassFormatError`。控制流或类型不一致时会报告 `VerifyError`，带有方法名和字节码偏移。

自定义加载器尚未解析的引用类型等情况仍有检查盲区。请用可信程序实验，不能靠这套验证器安全运行不可信的类文件。

[异常堆栈](src/native/native_throwable.rs) 支持获取 Java 调用帧、源码文件和行号，未捕获异常输出到标准错误。Native 调用没有独立 Java 栈帧。

每个[解释器栈](docs/runtime.md#捕获栈溢出后继续递归)的上限固定为 1024 个 Java 栈帧。类初始化使用的嵌套栈单独计数。`-Xmx` 只控制 Java 堆大小，暂不支持用 `-Xss` 调整栈大小。

线程支持覆盖启动、状态查询、守护线程、子线程异常处理、睡眠、等待、唤醒、中断、限时 join、同步块以及实例和静态同步方法。线程组支持查询、继承和显式指定，尚未实现完整的组内线程管理。每个 Java 线程都有自己的栈、解析缓存和[本地分配区（TLAB）](src/runtime/heap.rs)。小对象优先在本线程的分配区内分配。多个线程可以并行读写普通实例字段和数组元素，无需争用整台虚拟机的一把锁。静态字段各自加锁。JUC 支持仍不完整。

[Java 内存模型实现](docs/runtime-hardening.md#2-字段可见性和类初始化)覆盖监视器、线程启动与终止、中断、类初始化和字段发布。解释器对普通实例的 32/64 位数值字段使用 Acquire 读、Release 写，对同类型的 `volatile` 和 `final` 字段使用顺序一致的原子操作。解释器和 JIT 在构造器退出时处理 `final` 冻结。[并发测试](#java-内存模型与对象终结)尚未覆盖所有目标架构。

每个类单独记录初始化状态。执行 `<clinit>` 的线程可以递归访问本类，其他需要初始化该类的线程等待结果。无关的类可以并行初始化。默认 Full GC 会暂停全部 Java 工作线程。详见[运行时说明](docs/runtime.md#运行时怎么组织)和[并发测试](tests/concurrency/ConcurrentProbe.java)。

`ThreadLocal` 和 `InheritableThreadLocal` 由 JDK 管理。[AccessController.doPrivileged](src/native/native_access.rs) 支持 `PrivilegedAction` 和 `PrivilegedExceptionAction`，后者将受检异常包装为 `PrivilegedActionException`。Tomato 没有实现安全上下文或通用 JNI 动态库加载。

[`StrictMath` 的 20 个 Native 方法](src/native/native_math.rs) 使用 Rust 的浮点运算，单独处理了 `pow` 的特殊值和 `IEEEremainder` 的偶数舍入。部分函数使用容差验证，不保证与 JDK 8 的 fdlibm 逐位一致。

常用类的支持范围如下。

- [文件 IO](src/native/native_io.rs) 支持普通文件、目录、共享描述符、读写与追加。标准流由 JDK 创建，字符编解码走 JDK 的 `Charset`、`StreamDecoder` 和 `StreamEncoder`。在 Unix 上，`File` 和 NIO 共用系统的 `access` 权限检查。
- [NIO 网络](src/native/native_channel.rs) 支持 TCP 回环监听、客户端阻塞与非阻塞连接、多缓冲区读写。Java 8 的 `EPollArrayWrapper` 通过宿主 `poll` 等待事件。[Netty 测试](tests/frameworks/NettyChecks.java)覆盖同一台虚拟机内的客户端和服务端通信。UDP 通道支持单播、非阻塞接收和选择器事件，暂不支持组播和 UDP 多缓冲区读写。
- [Unix NIO](src/native/native_nio.rs) 支持本地路径、普通文件复制和时间属性。JDK 的 `FileChannel` 与文件流共享描述符，支持多缓冲区读写、定位、追加和截断。暂不支持 Windows NIO、文件锁、内存映射、扩展属性和目录监听。
- [ZIP 压缩与解压](src/native/native_zip.rs) 支持常用的 DEFLATE 流。[ZipFile](src/native/native_zipfile.rs) 用于只读访问，测试覆盖 UTF-8 文件名及存储和压缩两种条目。Excel 示例使用 JDK 的 `java.awt.Color`，当前仅支持无图形界面的运行方式。
- [网络](src/native/native_socket.rs) 支持主机名解析、TCP 连接和读超时、常用套接字选项、端点查询与半关闭。解析、连接、接收和读写前会向 GC 登记当前线程持有的引用。`ServerSocket(int)` 仍只监听 `127.0.0.1`。暂不支持反向 DNS。HTTPS 已验证本机的成功与拒绝路径，未覆盖所有证书类型、协议和密码套件。
- [反射](src/native/native_reflect.rs) 可以查询父类、直接接口、声明字段、方法、构造器和声明异常。只读查询不会执行目标类的静态初始化。[反射调用](src/native/native_access.rs) 支持字段和数组读写、方法调用、构造器、基本类型拓宽和目标异常包装。能读取嵌套类信息及签名属性，尚未完整支持注解解析和泛型反射。[启动属性](src/native/native_system.rs) 将 `sun.reflect.inflationThreshold` 设为 `Integer.MAX_VALUE`，让 JDK 持续使用 Native 反射入口，避免依赖 HotSpot 生成的特权访问器。
- `Random` 和 `ConcurrentHashMap` 直接使用 Java 8 实现。已验证顺序随机数流和并发计数，尚未验证全部并行流和并发集合操作。
- 日期测试覆盖 `Date`、`Instant`、`Duration`、闰日和时间进位。已验证 `SimpleDateFormat` 按 `Asia/Shanghai` 格式化 Unix 纪元。默认时区取自 `TZ` 或 `/etc/localtime` 的时区链接，无法识别链接时使用 UTC。
- 系统属性初始化默认使用 UTF-8 和 en_US。`System.getenv()` 可以读取启动 Tomato 的进程环境变量。

[两种收集器](#选择垃圾收集器)都只回收 Java 堆，不卸载类。即使开启并发 GC，采集所有线程的调用栈仍需要全局安全点。栈扫描按槽位中的引用判断存活，局部变量即使已不再使用，只要槽位尚未覆盖，对象仍可能保留到方法返回。[引用处理](docs/runtime.md#full-gc)支持弱引用、虚引用和引用队列。软引用在显式 GC 时保留，在堆分配遇到容量限制时按可达性清理。Java 8 的 `ReferenceHandler` 负责入队和执行 `Cleaner`，包括释放不再使用的直接缓冲区。`System.runFinalization()` 可协助处理[已经入队的终结任务](#java-内存模型与对象终结)。

`instanceof`、`checkcast`、反射类型检查和引用数组赋值共用[类型兼容性判断](src/interpreter/instructions/opcode_instanceof.rs)。查询尚未加载的接口时只读取类文件。创建引用数组不会初始化元素类。`Array.newInstance` 支持指定多维长度，已有的元素数组维度也计入 255 维上限。[ArrayDescriptorTest](jre/src/tomato/test/ArrayDescriptorTest.java) 检查维度边界和 `Class.forName` 对非法数组描述符抛出的 `ClassNotFoundException`。

[`System.arraycopy`](src/native/native_system.rs) 先检查类型和范围，支持同一数组内的重叠复制。确认两端元素类型相同时可直接复制。跨类型复制引用时逐个检查，遇到不兼容的元素会保留已复制的前缀。

## 许可与联系

Tomato 项目代码采用 [MIT 许可](LICENSE)。Java 运行库和第三方代码的许可信息请查看各自的声明。

项目联系邮箱为 <kgagag@163.com>。
