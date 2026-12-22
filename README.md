# Tomato

简体中文 | [English](README.en.md)

Tomato 是我用 Rust 写的 Java 8 虚拟机。它从 `.class` 文件读取字节码，默认逐条解释执行，也能用 `-Xjit` 把热点方法和循环编译成机器码。Java 堆、线程和垃圾回收由 Tomato 自己管理。

**Tomato 已经跑通了 [Spring Boot 2.7.18 Web 示例](#运行-spring-boot-web)。** Spring MVC 接收 JSON 订单。分别运行在 OpenJDK 和 Tomato 上的两个服务可以互读订单、共享 Redis 缓存，删除订单后另一端也能看到缓存失效。普通 JAR 和 Spring Boot 2 嵌套 JAR 均已实测。

想从小程序看起，可以先[跑两个线程](#快速运行)，或者把堆限制到 256 KiB，[观察一次 Full GC](docs/runtime.md#full-gc)。

## 为什么要自己写一个 JVM？

**为了面试找工作。**

我是个 Java 程序员。第一次写 JVM 用的是 C，当时连指针都没怎么弄明白，就要自己管内存，最后写崩了。

后来换 Rust 重写。第一版我用 `HashMap` 模拟 JVM 的堆。嫌它慢，又折腾出了一块连续内存，自己算字段偏移，自己管对象地址。

如果面试官问我“执行一条 `new` 指令时，JVM 做了什么？”，我希望能顺着自己写的代码，讲清楚类什么时候初始化、对象在堆上怎么分配、对象引用又是怎么压入操作数栈的。

## 从哪里开始

| 想看什么 | 可以从这里开始 |
| --- | --- |
| 字节码和异常 | [跟踪一次异常跳转](docs/runtime.md#跟踪一次异常跳转)，看 `1 / 0` 怎样进入 `catch` |
| 递归和栈溢出 | [捕获栈溢出后继续递归](docs/runtime.md#捕获栈溢出后继续递归)，看栈帧如何释放、同步锁何时解开 |
| Lambda 和方法引用 | [跟踪一次 Lambda 调用](docs/runtime.md#跟踪一次-lambda-调用)，看 `invokedynamic` 如何保存捕获变量 |
| 多线程 | [运行多线程示例](docs/runtime.md#运行多线程示例)，看操作系统线程如何执行 Java 代码、竞争对象锁 |
| 内存管理 | [Full GC](docs/runtime.md#full-gc)，看独立 GC 线程如何暂停解释器、广度优先标记并压缩堆 |
| 网络和标准库 | [在本机验证 HTTP](docs/runtime.md#在本机验证-http)，用浏览器或 curl 访问 Java 返回的中文页面 |
| Spring Web | [运行 Spring Boot Web](#运行-spring-boot-web)，用独立 HTTP 客户端访问内嵌 Tomcat |
| 若依 RuoYi | [查看若依支持情况](#若依-ruoyi-支持情况)，看如何启动若依后台和验证登录页 |
| Spring 容器 | [运行 Spring IoC](docs/testing.md#运行-spring-ioc)，验证构造器注入、`@Configuration`、`@Bean` 和 `@Autowired` |
| 数据库 | [MySQL JDBC 和 MyBatis](docs/testing.md#mysql-jdbc-和-mybatis)，验证 TLS、事务、Mapper 代理、XML 映射和动态 SQL |
| 常用框架 | [测过哪些框架和类库](#测过哪些框架和类库)，查看 Jackson、Fastjson2、OkHttp、Hutool、Apache POI 等的版本和实测范围 |
| 兼容性 | [与 OpenJDK 做差分测试](docs/testing.md#与-openjdk-做差分测试)，用同一份 Java 8 字节码比较执行结果 |
| 解释器性能 | [运行性能基准](docs/benchmarks.md#运行性能基准)，对比优化前后的 Tomato、OpenJDK 纯解释模式和默认模式 |
| 运行时实现 | [从字段写入看堆布局、方法查找和类初始化](docs/runtime.md#运行时怎么组织) |
| 回归测试 | [运行全部测试或增加用例](docs/testing.md#运行和增加回归测试) |
| 即时编译 | [开启 JIT](#开启-jit)，了解热点方法、循环和[性能实测](#性能概览) |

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

# 在 256 KiB 堆上观察等待线程和并发分配
./bin/tomato -Xmx256k -verbose:gc tomato/test/FullGcThreadTest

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

**Spring Boot 2 嵌套 JAR**　遇到 `org.springframework.boot.loader.JarLauncher` 时，Tomato 读取 `Start-Class` 并直接调用应用的 `main`。[启动器](src/classloader/boot_jar.rs) 自动在私有临时目录展开 `BOOT-INF/classes` 和各个依赖 JAR，按 `BOOT-INF/classpath.idx` 排序，未指定时沿用包内顺序。依赖保持独立，原包不变。程序正常退出时清理临时目录，强制终止可能留下临时文件。

可选的同名 `<jar>.d/` 目录在类路径最前面，能覆盖类和资源，只使用可信目录。嵌套包启动时设置 `spring.backgroundpreinitializer.ignore=true`，避免后台预热线程在类初始化期间与主线程争抢 JAR 锁。此模式使用 Tomato 的共享类表，未实现 Boot 专用类加载器隔离或嵌套 URL 协议。

只改 Rust 时，用 `cargo run --locked -- tomato/test/Test` 编译并运行最新代码。修改 Java 源码后需要重新打包 `tomato-tests.jar`，可以重跑 `./build.sh`。

### 开启 JIT

Tomato 默认从解释器开始执行。加上 `-Xjit` 后，它会统计方法调用次数，采样循环回跳。[编译器](src/jit/compiler.rs)把热点代码中的操作数栈值转换成虚拟寄存器，再由 Cranelift 生成机器码。即使一个方法只调用一次，里面的长循环也可以在运行中途切换到机器码。

```sh
./bin/tomato -Xjit -verbose:jit -Xmx512m -jar app.jar
./bin/tomato -Xint -Xmx512m -jar app.jar
```

虚拟机参数放在主类或 `-jar` 前面。`-verbose:jit` 会在每个编译入口首次执行后向标准错误输出记录。`-Xint` 强制使用解释器，优先于 `-Xjit`。默认热点阈值为 `-Xjit-threshold=1000`。每个线程的方法和循环默认共用 1024 个缓存位置，满了使用 CLOCK 算法，复用过的入口可以多留一轮。可用 `-Xjit-cache-entries=2048` 调整容量。

加上 `-Xjit-stats`，程序结束时会向标准错误输出编译失败原因、机器码执行次数和回退最多的指令。若依等常驻服务可以用 `-Xjit -Xjit-stats=500000`，每进入机器码 50 万次输出一份[累计统计](docs/jit.md#怎样看-jit-统计)。

JIT 能为一个调用点内联最多两种接收者类型，复用已解析的类常量，分配对象和数组，并[直接读写字段和数组](src/jit/compiler/heap.rs)。比如一个方法先更新计数器，再访问数组。如果下标越界，Tomato 会恢复 Java 栈帧，从出错的数组指令继续，由解释器抛异常。之前的计数只会加一次。

JIT 面向 64 位 AArch64 和 x86-64，本地验证平台为 macOS arm64。静态初始化和带异常表的方法也可以单独编译热点循环。异常处理和同步方法仍由解释器执行。不同线程可以同时编译和执行机器码，已编译的入口可跨线程复用。详见[从操作数栈到机器码](docs/jit.md)。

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
```

脚本同时启动两个启用 `redis` 配置的 Spring Boot 服务。Spring Boot 自动配置 Jedis 和 Spring Data Redis 2.7.18。[RedisOrderStore](tests/frameworks/RedisOrderStore.java) 用 `StringRedisTemplate` 生成订单号，用 `RedisTemplate` 保存可序列化的订单。两个服务各跑 13 项检查，另外 12 项验证双向互读、跨进程缓存命中和删除后失效。结束时脚本关闭两个应用和临时 Redis。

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
```

本地实测两种模式都能返回登录表单。另一次 JIT 测试中，演示账号通过验证码登录后，成功打开了首页、用户管理、角色管理和部门管理页面，并通过了用户、角色、部门和菜单等列表的只读查询检查。测试只覆盖了部分功能。

看到 `若依启动成功` 后访问[登录页](http://127.0.0.1:8090/login)。[准备脚本](tests/frameworks/ruoyi.py) 不会重打包。它在原包旁边创建本地目录，设置回环端口、日志路径和 Ehcache 内存缓存，并放入[验证码控制器](tests/frameworks/ruoyi/TomatoCaptchaController.java)。首次请求验证码时，浏览器识别库要初始化大量规则，可能需要几分钟。本机 JDK 在准备时生成字形，运行时 Tomato 绘制 PNG，若依和 Shiro 仍负责出题和校验。这个适配器只用于本地演示，Tomato 的原生 AWT 绘图功能仍不完整。

运行 `python3 -B tests/frameworks/ruoyi/check.py --port 8090` 检查验证码图片格式、刷新与缓存策略，不提交登录表单。

## 如何检查一次构建

[Tomato CI](.github/workflows/ci.yml) 依次检查 Rust 格式和代码规范、运行 Rust 测试、构建项目、核对 Java 回归、JIT 和并发专项测试结果，并确认工作区保持干净。准备好 Python 3 和[构建工具](#快速运行)后，可以在干净的项目目录里执行同样的检查。

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
./build.sh
python3 tests/test_reports.py
python3 tests/jit.py
python3 tests/concurrency/run.py --tomato bin/tomato --rounds 0
git status --short
```

本地实测通过 88 项 Rust 测试和 Java 统一入口 `Test` 的 1,565 项检查。[报告脚本](tests/test_reports.py)还核对了 `Test0` 和 207 个独立程序，结果有重叠。

[JIT 专项测试](tests/jit.py)会在 OpenJDK、Tomato 解释模式和 JIT 模式下核对 JitProbe 的 227 行输出。另有分配与多态测试，检查 GC 后的对象、数组类型异常和接收者类型变化。缓存测试检查被淘汰的方法和循环能否重新编译。另行运行的[差分测试](docs/testing.md#与-openjdk-做差分测试)与 OpenJDK 核对 2,307 项结果，需要完整的 Java 8 类库。

## 测过哪些框架和类库

在 macOS 上，Tomato 使用 Linux 版 Amazon Corretto 8 类库运行以下用例，并与 OpenJDK 17 比较结果。表中列出各组通过的检查。Spring Boot Web、Spring IoC、MySQL 和 Redis 测试分别运行，其他 5 组共 25 项由同一脚本运行。点击场景名称可查看测试代码。

| 场景 | 实测框架和类库 | 验证了什么 | 通过 |
| --- | --- | --- | ---: |
| [Spring Boot Web](tests/frameworks/BootChecks.java) | Spring Boot 2.7.18、Spring MVC 5.3.39、Tomcat 9.0.83、Jackson 2.17.2 | HTTP、JSON 订单、异常处理、缓存与关闭。见[复现步骤](#运行-spring-boot-web) | 每个虚拟机 13/13 |
| [Spring Boot 接入 Redis](tests/frameworks/RedisOrderStore.java) | Spring Data Redis 2.7.18、Jedis 3.9.0 | 两边分别运行 Web 测试，双向互读序列化订单，验证跨进程缓存命中和失效 | 两端共 38/38 |
| [Spring IoC](tests/spring/SpringProbe.java) | Spring Framework 5.3.39 | 构造器注入、`@Autowired`、`@Configuration`、`@Bean`、单例与原型作用域、初始化与销毁 | 13/13 |
| [MySQL JDBC](tests/frameworks/JdbcChecks.java) | MySQL Connector/J 8.3.0 | TLS、中文、预编译参数、金额、日期、空值、SQL 异常恢复、关闭连接，另在临时表验证批处理和事务 | 13/13 |
| [MyBatis](tests/frameworks/ItemMapper.xml) | MyBatis 3.5.16 | Mapper 接口代理、注解查询、XML 的 `resultMap` 和 `<choose>` 两个分支 | 3/3 |
| [Redis](docs/testing.md#redis-和-jedis) | Jedis 3.9.0、Redis 8.8.0 | 字符串、自动过期、哈希、事务、WATCH、连接池、断线重连、两个虚拟机互读 Java 对象 | 16/16 |
| [JSON](tests/frameworks/JsonChecks.java) | Gson 2.9.0、Jackson 2.17.2、Fastjson2 2.0.53、Hutool 5.8.38 | 含中文、换行和整数数组的对象序列化与反序列化，Jackson 流式解析 | 5/5 |
| [HTTP](tests/frameworks/NetChecks.java) | Apache HttpClient 4.5.13、HttpCore 4.4.13、OkHttp 3.14.9、Okio 1.17.5、Hutool 5.8.38 | 向本机服务发送 GET 请求，解析响应并核对中文正文 | 5/5 |
| [文件](tests/frameworks/FileChecks.java) | Apache Commons IO 2.15.0、Okio 1.17.5、Hutool 5.8.38 | UTF-8 文件读写、文件与流复制、路径规范化和扩展名提取 | 5/5 |
| [加解密与摘要](tests/frameworks/CryptoChecks.java) | Bouncy Castle 1.80、Java 8 JCE、Hutool 5.8.38、Apache Commons Codec 1.16.0 | 核对 AES-128 加密和解密结果、SHA-256 摘要 | 5/5 |
| [Excel](tests/frameworks/ExcelChecks.java) | Apache POI 5.2.5、JExcelAPI 2.6.12、Hutool 5.8.38 | 读写 XLS、XLSX，核对中文和数值单元格，解析 `AA42` 地址 | 5/5 |

Excel 组还让 OpenJDK 重新打开 Tomato 写出的 4 份工作簿，核对工作表名、中文和数值。HTTP 组只访问 `127.0.0.1`，TLS 握手和证书校验见[本机 HTTPS 测试](docs/runtime.md#本机-https-测试)。这些结果只覆盖表中操作，测试脚本会合并依赖到临时 JAR，未验证多 JAR 类路径。

[复测 25 个框架用例](docs/testing.md#复测-25-个框架用例) · [MySQL JDBC 和 MyBatis](docs/testing.md#mysql-jdbc-和-mybatis) · [Spring IoC](docs/testing.md#运行-spring-ioc)

## 性能概览

[测试程序](tests/benchmark/Compare.java)在 macOS arm64 上运行同一份 Java 8 字节码，Java 堆为 64 MiB，对照版本为 OpenJDK 17.0.19。两种 Tomato 模式使用同一个 PGO 构建。表中单位为**微秒/任务**。每组预热后采样 7 次取中位数，再取 3 个独立进程的中位数。加速比为 Tomato 解释耗时除以 JIT 耗时。

| 任务 | Tomato 解释模式 | Tomato JIT | OpenJDK 默认模式 | Tomato 加速比 |
|---|---:|---:|---:|---:|
| 整数运算 | 3,937.65 | 97.08 | 48.04 | 40.56× |
| 静态调用 | 8,910.97 | 96.14 | 48.29 | 92.69× |
| 递归计算斐波那契数 | 1,609.73 | 981.55 | 8.93 | 1.64× |
| 数组求和 | 3,682.29 | 81.25 | 16.27 | 45.32× |
| 数组复制 | 14.98 | 13.69 | 4.72 | 1.09× |
| 排序 | 2,006.18 | 236.01 | 18.70 | 8.50× |
| 对象创建与字段读取 | 3,877.03 | 3,250.06 | 39.01 | 1.19× |
| HashMap 查询 | 3,073.41 | 149.40 | 6.41 | 20.57× |
| StringBuilder 拼接与哈希 | 1,295.74 | 132.52 | 4.90 | 9.78× |

例如，HashMap 任务用 1024 个已有字符串键查询 4096 次，字符串任务拼接 500 条记录后计算哈希。这些数据不含启动时间，不能直接推算 Web 请求耗时。

```sh
./build.sh --pgo
python3 tests/benchmark/compare.py --tomato bin/tomato --jit
python3 tests/benchmark/compare.py --tomato bin/tomato --jit --access
python3 tests/benchmark/compare.py --tomato bin/tomato --jit --hashmap
```

[HashMap 专项基准](tests/benchmark/HashMapBench.java) 每批执行 4096 次操作，分开测查询、默认容量插入、初始容量 8192 的插入和覆盖已有键。字符串键已计算过哈希值，整数值提前装箱。计时包含 `put` 返回值检查和首次分配桶数组，构造 Map、核对大小及逐键读回都在计时之外。原始样本保存在 `target/benchmark-hashmap-jit.csv`。

第一组结果保存到 `target/benchmark-jit.csv`。第二组单独比较[局部变量、字段、getter 和数组读取](tests/benchmark/AccessCost.java)，结果保存到 `target/benchmark-access-jit.csv`。两个历史版本的对比见[解释器性能基准](docs/benchmarks.md#运行性能基准)。

## 当前边界

[Unsafe](src/native/native_unsafe.rs) 支持查询布局，以及对 int、long 和引用类型的实例字段和数组元素做读写与 CAS。CAS 直接比较并交换对齐的 32 位或 64 位值。`java.nio.Bits` 可通过 `allocateMemory`、`putLong`、`getByte` 和 `freeMemory` 判断字节序。堆外缓冲区使用虚拟地址，单独设有与 `-Xmx` 等大的总容量限制，不暴露宿主机指针。

Tomato 面向 Java 8 字节码的学习和实验。支持按主类名或应用 JAR 启动。未绑定的 Native 方法会抛出 `UnsatisfiedLinkError`。暂未实现旧式 `jsr` / `ret` 子例程。读取常量池、方法体或异常表时遇到文件截断，类加载器会报告 `ClassFormatError`。遇到未知操作码、算术指令空栈或读取未初始化的局部变量时，解释器会报告 `VerifyError`，附带方法名和字节码偏移。当前只在执行时检查部分指令，尚无完整的字节码验证器。损坏的类文件仍可能触发 Rust `panic`，请用小型、可信的程序进行实验。

[异常堆栈](src/native/native_throwable.rs) 支持获取 Java 调用帧、源码文件和行号，未捕获异常输出到标准错误。Native 调用没有独立 Java 栈帧。

每个[解释器栈](docs/runtime.md#捕获栈溢出后继续递归)的上限固定为 1024 个 Java 栈帧。类初始化使用的嵌套栈单独计数。`-Xmx` 只控制 Java 堆大小，暂不支持用 `-Xss` 调整栈大小。

线程支持覆盖启动、状态查询、守护线程、子线程异常处理、睡眠、等待、唤醒、中断、限时 join、同步块以及实例和静态同步方法。线程组支持查询、继承和显式指定，尚未实现完整的组内线程管理。每个线程有自己的栈、分配区和解析缓存。普通字段和数组元素可以并发读写，静态字段各自加锁。尚未完整实现 Java 内存模型、线程组和 JUC。

每个类单独记录初始化状态。执行 `<clinit>` 的线程可以递归访问本类，其他需要初始化该类的线程等待结果。无关的类可以并行初始化。Full GC 仍会暂停全部 Java 工作线程。详见[运行时说明](docs/runtime.md#运行时怎么组织)和[并发测试](tests/concurrency/ConcurrentProbe.java)。

`ThreadLocal` 和 `InheritableThreadLocal` 由 JDK 管理。[AccessController.doPrivileged](src/native/native_access.rs) 支持 `PrivilegedAction` 和 `PrivilegedExceptionAction`，后者将受检异常包装为 `PrivilegedActionException`。Tomato 没有实现安全上下文或通用 JNI 动态库加载。

[`StrictMath` 的 20 个 Native 方法](src/native/native_math.rs) 使用 Rust 的浮点运算，单独处理了 `pow` 的特殊值和 `IEEEremainder` 的偶数舍入。部分函数使用容差验证，不保证与 JDK 8 的 fdlibm 逐位一致。

常用类的支持范围如下。

- [文件 IO](src/native/native_io.rs) 支持普通文件、目录、共享描述符、读写与追加。标准流由 JDK 创建，字符编解码走 JDK 的 `Charset`、`StreamDecoder` 和 `StreamEncoder`。在 Unix 上，`File` 和 NIO 共用系统的 `access` 权限检查。
- [NIO 网络](src/native/native_channel.rs) 支持 TCP 回环监听和服务端通道读写。Java 8 的 `EPollArrayWrapper` 通过宿主 `poll` 等待事件。当前范围不包括客户端 `SocketChannel.connect`、UDP 和多缓冲区读写。
- [Unix NIO](src/native/native_nio.rs) 支持本地路径、普通文件复制和时间属性。JDK 的 `FileChannel` 与文件流共享描述符，支持读写、定位、追加和截断。暂不支持 Windows NIO、文件锁、内存映射、扩展属性、目录监听和批量缓冲区读写。
- [ZIP 压缩与解压](src/native/native_zip.rs) 支持常用的 DEFLATE 流。[ZipFile](src/native/native_zipfile.rs) 用于只读访问，测试覆盖 UTF-8 文件名及存储和压缩两种条目。Excel 示例使用 JDK 的 `java.awt.Color`，当前仅支持无图形界面的运行方式。
- [网络](src/native/native_socket.rs) 支持主机名解析、TCP 连接和读超时、常用套接字选项、端点查询与半关闭。解析、连接、接收和读写前会向 GC 登记当前线程持有的引用。`ServerSocket(int)` 仍只监听 `127.0.0.1`。暂不支持反向 DNS。HTTPS 已验证本机的成功与拒绝路径，未覆盖所有证书类型、协议和密码套件。
- [反射](src/native/native_reflect.rs) 可以查询父类、直接接口、声明字段、方法、构造器和声明异常。只读查询不会执行目标类的静态初始化。[反射调用](src/native/native_access.rs) 支持字段和数组读写、方法调用、构造器、基本类型拓宽和目标异常包装。能读取嵌套类信息及签名属性，尚未完整支持注解解析和泛型反射。[启动属性](src/native/native_system.rs) 将 `sun.reflect.inflationThreshold` 设为 `Integer.MAX_VALUE`，让 JDK 持续使用 Native 反射入口，避免依赖 HotSpot 生成的特权访问器。
- `Random` 和 `ConcurrentHashMap` 直接使用 Java 8 实现。已验证顺序随机数流和并发计数，尚未验证全部并行流和并发集合操作。
- 日期测试覆盖 `Date`、`Instant`、`Duration`、闰日和时间进位。已验证 `SimpleDateFormat` 按 `Asia/Shanghai` 格式化 Unix 纪元。默认时区取自 `TZ` 或 `/etc/localtime` 的时区链接，无法识别链接时使用 UTC。
- 系统属性初始化默认使用 UTF-8 和 en_US。`System.getenv()` 可以读取启动 Tomato 的进程环境变量。GC 仍将弱引用的目标当作强引用，引用队列只支持显式操作。

Full GC 只回收 Java 堆，不卸载类。栈扫描按槽位中的引用判断存活，局部变量即使已不再使用，只要槽位尚未覆盖，对象仍可能保留到方法返回。暂未实现 Java 弱引用处理和终结器。

`instanceof`、`checkcast`、反射类型检查和引用数组赋值共用[类型兼容性判断](src/interpreter/instructions/opcode_instanceof.rs)。查询尚未加载的接口时只读取类文件。创建引用数组不会初始化元素类。`Array.newInstance` 支持指定多维长度，已有的元素数组维度也计入 255 维上限。[ArrayDescriptorTest](jre/src/tomato/test/ArrayDescriptorTest.java) 检查维度边界和 `Class.forName` 对非法数组描述符抛出的 `ClassNotFoundException`。

[`System.arraycopy`](src/native/native_system.rs) 先检查类型和范围，再整段复制同类型的一维基本类型数组，也支持同一数组内的重叠复制。跨数组复制引用时逐个检查，遇到不兼容的元素会保留已复制的前缀。

## 许可与联系

Tomato 项目代码采用 [MIT 许可](LICENSE)。Java 运行库和第三方代码的许可信息请查看各自的声明。

项目联系邮箱为 <kgagag@163.com>。
