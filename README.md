# Tomato

简体中文 | [English](README.en.md)

Tomato 是我用 Rust 写的 Java 8 虚拟机。它从 `.class` 文件读取字节码，逐条解释执行，自己管理 Java 堆、线程和垃圾回收。

**Tomato 已经跑通了 [Spring Boot 2.7.18 Web 示例](#运行-spring-boot-web)。** 内嵌 Tomcat 监听本机端口，Spring MVC 把 `GET /hello?name=Tomato` 交给 Controller，客户端收到 HTTP 200 和 `Hello Tomato`。示例使用合并依赖的普通 JAR，暂不支持 Boot 的嵌套 JAR。

想从小程序看起，可以先[跑两个线程](#快速运行)，或者把堆限制到 256 KiB，[观察一次 Full GC](#full-gc)。

## 为什么要自己写一个 JVM？

**为了面试找工作。**

我是个 Java 程序员。第一次写 JVM 用的是 C，当时连指针都没怎么弄明白，就要自己管内存，最后写崩了。

后来换 Rust 重写。第一版我用 `HashMap` 模拟 JVM 的堆。嫌它慢，又折腾出了一块连续内存，自己算字段偏移，自己管对象地址。

如果面试官问我“执行一条 `new` 指令时，JVM 做了什么？”，我希望能顺着自己写的代码，讲清楚类什么时候初始化、对象在堆上怎么分配、对象引用又是怎么压入操作数栈的。

## 从哪里开始

| 想看什么 | 可以从这里开始 |
| --- | --- |
| 字节码和异常 | [跟踪一次异常跳转](#跟踪一次异常跳转)，看 `1 / 0` 怎样进入 `catch` |
| 递归和栈溢出 | [捕获栈溢出后继续递归](#捕获栈溢出后继续递归)，看栈帧如何释放、同步锁何时解开 |
| Lambda 和方法引用 | [跟踪一次 Lambda 调用](#跟踪一次-lambda-调用)，看 `invokedynamic` 如何保存捕获变量 |
| 多线程 | [运行多线程示例](#运行多线程示例)，看操作系统线程如何执行 Java 代码、竞争对象锁 |
| 内存管理 | [Full GC](#full-gc)，看独立 GC 线程如何暂停解释器、广度优先标记并压缩堆 |
| 网络和标准库 | [在本机验证 HTTP](#在本机验证-http)，用浏览器或 curl 访问 Java 返回的中文页面 |
| Spring Web | [运行 Spring Boot Web](#运行-spring-boot-web)，用独立 HTTP 客户端访问内嵌 Tomcat |
| 若依 RuoYi | [查看若依支持情况](#若依-ruoyi-支持情况)，看如何启动若依后台和验证登录页 |
| Spring 容器 | [运行 Spring IoC](#运行-spring-ioc)，验证构造器注入、`@Configuration`、`@Bean` 和 `@Autowired` |
| 数据库 | [MySQL JDBC 和 MyBatis](#mysql-jdbc-和-mybatis)，验证 TLS、事务、Mapper 代理、XML 映射和动态 SQL |
| 常用框架 | [测过哪些框架和类库](#测过哪些框架和类库)，查看 Jackson、Fastjson2、OkHttp、Hutool、Apache POI 等的版本和实测范围 |
| 兼容性 | [与 OpenJDK 做差分测试](#与-openjdk-做差分测试)，用同一份 Java 8 字节码比较执行结果 |
| 解释器性能 | [运行性能基准](#运行性能基准)，对比优化前后的 Tomato、OpenJDK 纯解释模式和默认模式 |

## 快速运行

需要 Rust 稳定版工具链、JDK 和 Maven。仓库自带 Java 8 的 [rt.jar](jre/lib/rt.jar)，可以使用 JDK 17 编译 Java 8 字节码。以下命令已在 macOS 和 OpenJDK 17 上验证。

```sh
git clone https://gitee.com/dogqin/tomato.git
cd tomato
./build.sh
./bin/tomato tomato/test/ThreadCounterDemo
```

[ThreadCounterDemo](jre/src/tomato/test/ThreadCounterDemo.java) 启动两个线程，各调用 1000 次同一个实例的同步方法。主线程用 `join()` 等待它们结束，成功时会看到 `synchronized count=2000`。

[build.sh](build.sh) 把解释器、原版 Java 8 类库和独立的测试包放进 `bin/`。macOS 也可以在 Finder 中双击 [build.command](build.command)。Windows 用户可在项目根目录运行 [build.bat](build.bat)，然后执行 `bin\tomato.exe tomato/test/ThreadCounterDemo`。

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

启动器读取清单主段，支持续行。缺少 JAR 路径、无法打开文件或读不到主类声明时，启动器以状态码 2 退出。Tomato 从应用 JAR 加载业务类和依赖类。JDK 8 的资源查找可以使用清单的 `Class-Path`，例如让 Spring 从目录扫描组件。暂不支持直接启动 Spring Boot 嵌套 JAR。

只改 Rust 时，用 `cargo run --locked -- tomato/test/Test` 编译并运行最新代码。修改 Java 源码后需要重新打包 `tomato-tests.jar`，可以重跑 `./build.sh`。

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

构建工具会复制 JCE、SunJCE、`java.security` 和加密策略文件。若发行版包含 JSSE，还会把配套的 `rt.jar`、`jsse.jar`、`resources.jar`、证书库、时区表和货币表一同装到 `bin/lib/`。JSSE 调用的 JDK 内部 API 会随版本变化，因此同一次运行只使用一份 `rt.jar`。Tomato 仍然自己解释字节码。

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
```

[boot.py](tests/frameworks/boot.py) 从 Maven Central 补齐缺少的依赖，把应用、依赖和合并后的 `META-INF/spring.factories` 打进同一个临时 JAR。脚本先用 OpenJDK 运行，再用 Tomato 运行，两边的堆上限都设为 128 MiB。依赖已缓存时可以省略 `--download`。

Python 客户端分别向两个服务发送三次请求，逐次核对 HTTP 200 和响应正文，再通知容器关闭并检查退出状态。以下是 Tomato 通过时的输出。

```text
tomato
tomato/test/BootHttpTomato passed
tomato/test/BootHttpSpring passed
tomato/test/BootHttpAgain passed
tomato/test/BootClose passed
```

### 用浏览器或 curl 访问

自动测试结束后会删除临时 JAR。想自己发请求，可以在项目根目录运行下面的命令，复用同一套打包逻辑生成 `target/boot-web.jar`。如果本地已有这个文件，直接执行最后一行即可。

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
```

返回启动服务的终端，按回车关闭 Tomcat。看到 `tomato/test/BootClose passed` 表示应用上下文已关闭。

### 一次请求怎样进入 Controller

1. Tomcat 通过 `ServerSocketChannel` 接收连接。[Tomato 的 NIO 实现](src/native/native_channel.rs) 用宿主系统的 `poll` 等待网络事件。等待时会释放 VM 锁，其他 Java 线程可以继续执行。
2. Tomcat 解析 HTTP 请求，交给 Spring MVC 的 `DispatcherServlet`。Spring MVC 匹配 `/hello`，把查询参数 `name` 传给上面的 `hello()`。
3. Tomato 执行方法的字节码，得到字符串。Spring MVC 把它写入响应，Tomcat 再通过网络通道发给客户端。

**已知限制**　测试使用普通 JAR，不能直接运行含 `BOOT-INF/lib` 的嵌套 JAR。复测时有一次启动失败，`SimpleFormatter` 初始化期间与其他线程竞争锁，触发 `Contended monitor during nested class initialization`。随后连续 8 次冷启动均通过，这个[类初始化限制](#当前边界)仍然存在。

## 若依 RuoYi 支持情况

Tomato 已启动[若依（RuoYi）4.8.4](https://github.com/yangzongzhuan/RuoYi/tree/cb0a9123cb9a95ea0dc2755387b111e34b0ad905) （`springboot2` 分支）的 `RuoYiApplication`。实测 Spring 初始化了 Shiro、MyBatis 和 Druid，连接本机 MySQL，内嵌 Tomcat 在 8089 端口响应 `GET /login`，返回 HTTP 200 和若依登录表单。

另用同一份 Java 8 字节码在 Tomato 和 OpenJDK 17 上做了三项业务逻辑对照测试，以下三项均通过。

| 测试方法 | 验证内容 |
| --- | --- |
| `SysMenuServiceImpl.getChildPerms()` | 传入顺序打乱的四个菜单，检查生成的三级菜单树及同级节点顺序 |
| `SysUser.isAdmin()` | 用户 ID 为 1 时返回 `true`，为 2 时返回 `false` |
| `AjaxResult` | 检查成功、警告和错误三种状态，确认成功响应的 `data` 保留了传入的菜单树 |

直接运行原版 `ruoyi-admin.jar` 仍会在 Spring Boot 的 `JarLauncher` 报错 `Unable to determine code source archive`。[打包脚本](tests/frameworks/ruoyi.py) 将应用类与依赖类合到普通 JAR，合并 Spring 配置，展开资源供框架扫描。测试包保留若依原始字节码，单独配置日志目录和 Ehcache 内存缓存，并增加一个验证码图片接口。

先按上面的 Spring Boot 示例准备完整的 Java 8 运行库。以下命令假设若依与 Tomato 目录同级，若依已完成 Maven 打包、建表，并在项目外的私有配置文件中设置了本地数据源。打包目标必须是新目录。

```sh
python3 tests/frameworks/ruoyi.py ../RuoYi/ruoyi-admin/target/ruoyi-admin.jar target/ruoyi-web
config="$(cd ../RuoYi/.local && pwd)/local.properties"
cd target/ruoyi-web
../../bin/tomato -Xmx512m -jar "$PWD/ruoyi.jar" \
  --server.address=127.0.0.1 --server.port=8089 \
  --spring.config.additional-location="file:$config" \
  --logging.config=classpath:logback.xml --ruoyi.profile="$PWD/upload"
```

看到 `若依启动成功` 后访问 [登录页](http://localhost:8089/login)。首次创建会话时，浏览器识别库还要加载大量规则，可能需要几分钟。

**验证码适配**　Tomato 尚未实现 Kaptcha 依赖的 AWT 字体和绘图接口。打包时由本机 JDK [生成字形](tests/frameworks/ruoyi/BuildGlyphs.java)。运行时，带 `type` 参数的验证码请求由[测试包的控制器](tests/frameworks/ruoyi/TomatoCaptchaController.java)处理，使用若依配置的 Kaptcha 生成题目，将校验值存入原有会话，交给 Shiro 验证。[图片渲染器](tests/frameworks/ruoyi/CaptchaPng.java)在 Tomato 上生成 160 × 60 的 PNG。此适配仅用于本地演示。

在项目根目录运行 `python3 tests/frameworks/ruoyi/check.py` 可检查算术、换图和字符验证码的图片格式及缓存策略。脚本不会提交登录表单。

## 跟踪一次异常跳转

先看 `javac` 为 `TryCatchTest01.test()` 生成了什么。

```sh
javap -classpath bin/tomato-tests.jar -c tomato.test.TryCatchTest01
```

下面节选了这个方法的关键指令和异常表。

```text
 3: iconst_1
 4: iconst_0
 5: idiv
 6: istore_2
 7: goto          15
10: astore_2
11: sipush        200

Exception table:
   from    to  target type
      3     7    10   Class java/lang/Exception
```

正常运行时，Tomato 默认关闭逐条指令日志。对照上面的异常表，可以从源码追踪执行位置为什么从偏移量 5 跳到 10。

1. [`idiv`](src/interpreter/instructions/opcode_math.rs) 从操作数栈取出两个整数，发现除数为零，返回 `ArithmeticException`。
2. [解释器](src/interpreter/instructions/op_code.rs) 把错误交给 [异常分发器](src/exception.rs)。偏移量 5 落在保护区间 `[3, 7)`，而 `ArithmeticException` 是 `Exception` 的子类，因此命中这条记录。
3. 分发器清空当前帧的操作数栈，压入异常对象引用，把 `pc` 设为 10。`astore_2` 将异常引用存进局部变量表，随后执行 `catch` 块中的赋值。

如果当前方法没有匹配的处理器，分发器就弹出栈帧，带着同一个异常对象继续向上查找。调用者的 `pc` 可能已经指向下一条指令，所以 [栈帧](src/common/stack_frame.rs) 单独保留了 `instruction_pc`，用它判断调用指令是否位于 `try` 范围内。

### 捕获栈溢出后继续递归

栈已经满了，为什么还能在 `catch` 里调用另一个递归方法？[ExceptionFlowTest](jre/src/tomato/test/ExceptionFlowTest.java) 先让 `recurse()` 无限调用自己，捕获异常后再用递归算出 1 到 10 的和。

```java
private static void recurse() {
    recurse();
}

private static int sum(int n) {
    return n == 0 ? 0 : n + sum(n - 1);
}

public static int testStackOverflowRecovery() {
    try {
        recurse();
        return Result.FAILED;
    } catch (StackOverflowError e) {
        return e.getMessage() == null && sum(10) == 55 ? Result.SUCCESS : Result.FAILED;
    }
}
```

每次调用 Java 方法时，[`push_stack_frame`](src/common/stack_frame.rs) 都会在创建新栈帧前检查当前栈深度。栈里已有 1024 帧时，下一次调用就会抛出 `StackOverflowError`。`main` 和测试方法也占用栈帧，因此实际能递归的次数取决于调用前的栈深度。

这里的 `catch` 写在 `testStackOverflowRecovery()` 里。[异常分发器](src/exception.rs) 找到它之前，已经逐层弹出了所有 `recurse()` 的栈帧，给 `sum(10)` 腾出了空间。如果递归方法带有 `synchronized`，每弹出一帧也会释放一层重入锁。

```sh
cargo run --locked -- tomato/test/ExceptionFlowTest
```

通过时会打印 10 行 `tomato/test/ExceptionFlowTest passed`。最后三项分别检查捕获后能否算出 55、退出同步递归后是否已完全释放锁，以及子线程能否独立捕获异常并继续执行。

## 运行时怎么组织

每个 Java 线程都有自己的虚拟机栈。线程可以同时执行局部计算，读写堆或元空间时需要取得同一把运行时锁。

```text
JavaThread A                  JavaThread B
  栈帧、局部变量、操作数栈       栈帧、局部变量、操作数栈
       │                           │
       └─────────────┬─────────────┘
                     ▼
              Arc<Mutex<Vm>>
               ├── Metaspace   类、方法、静态字段
               └── Heap        对象、数组、对象 ID 到地址的映射
```

在 [vm.rs](src/runtime/vm.rs) 里，`Arc` 让多个线程持有同一个 `Vm`，`Mutex` 保证每次只有一个线程能操作它。Java 的 `synchronized` 由[对象监视器](src/runtime/threads.rs)实现。线程可以在持有 Java 对象锁时交出运行时锁，例如在同步方法中调用 `Thread.sleep()`。

以 `obj.value = 42` 为例，`putfield` 需要分别确定写入哪个对象，以及写入对象内的哪一个字段。

```text
操作数栈中的对象 ID  →  address_map[id]  →  对象在堆中的起始位置
常量池中的 Fieldref  →  类名、字段名、描述符  →  字段偏移量

字段位置 = 对象起始位置 + 6 字节对象头 + 字段偏移量
```

- [堆](src/runtime/heap.rs) 用 `Vec<u8>` 存放对象和数组。普通对象的头部包含 2 字节标记区和 4 字节类 ID，分配大小按 8 字节对齐。引用值 0 表示 `null`。
- [类加载器](src/classloader/class_loader.rs) 从父类的 `instance_size` 开始为子类分配字段偏移，保留父类私有字段的空间。静态字段的值保存在类元数据中。
- [元空间](src/runtime/metaspace.rs) 从 `Fieldref` 指定的类开始，沿继承链匹配字段名和描述符。可以用 [FieldHidingTest](jre/src/tomato/test/FieldHidingTest.java) 和 [FieldDescriptorTest](jre/src/tomato/test/FieldDescriptorTest.java) 分别观察同名字段和同名异型字段的行为。

继续读源码时，可以按感兴趣的问题选择入口。

| 想看什么 | 从哪里开始 |
| --- | --- |
| 如何找到并执行 `main(String[])` | [main.rs](src/main.rs) |
| 常量池、方法、字段和异常表如何表示 | [class.rs](src/classfile/class.rs) |
| 方法调用怎样传参、创建栈帧、返回结果 | [opcode_invoke.rs](src/interpreter/instructions/opcode_invoke.rs) · [opcode_return.rs](src/interpreter/instructions/opcode_return.rs) |
| 实例字段和静态字段如何读写 | [opcode_field.rs](src/interpreter/instructions/opcode_field.rs) · [opcode_static.rs](src/interpreter/instructions/opcode_static.rs) |
| Native 方法怎样映射到 Rust 函数 | [native.rs](src/native/native.rs) 按类名、方法名和方法描述符分发 |

### 每次调用方法都要用方法名查表吗？

以 `invokestatic #7` 为例，`#7` 指向调用方的常量池。首次解析普通方法引用时，[解释器](src/interpreter/instructions/opcode_invoke.rs) 用类名、方法名和描述符查找声明方法，把类下标和方法下标存入调用方的 `resolved_methods[7]`。下次可以直接读取 `classes[class_id].method_info[method_id]`。[缓存测试](tests/method_cache.rs) 在第一次调用后清空字符串查找表，验证第二次调用仍能找到方法。

`invokevirtual` 和 `invokeinterface` 还要根据实际对象选择实现。例如同一行 `list.add(x)` 先后传入两个 `ArrayList`，第二次可直接复用第一次选中的方法。换成 `LinkedList` 就要重新查找。每个调用类的每个方法引用最多缓存一种接收者类型，缓存中只存下标，不持有 Java 对象。参数检查照常执行，`null`、数组和 `super` 调用不走这个缓存。

例如 `(JD[I)V` 表示接收 `long`、`double`、`int[]` 三个参数，共占五个局部变量槽。首次调用时，解释器把参数在描述符中的位置和总槽数记到 `parameter_layouts`。下次直接用这些位置检查传入的引用类型。

同一个方法递归调用 100 次会创建 100 个[栈帧](src/common/stack_frame.rs)。每个栈帧都有自己的 `pc`、局部变量和操作数栈。它们用 `Arc<MethodBody>` 共享字节码、类名、方法名和描述符，入栈时只复制引用。

方法正常返回后，线程可以留下清空的局部变量表和操作数栈供下次调用使用。每个线程最多保留 32 组，两块数组的容量合计超过 256 个槽就直接释放。下次调用会把局部变量重新标记为未初始化。

循环反复执行同一条 [`ldc`](src/interpreter/instructions/opcode_ldc.rs) 时，当前栈帧记住最近一次加载数字常量的指令位置和数值。再次命中这个位置可以直接压栈，省去获取运行时锁的开销。字符串和类对象仍通过运行时读取。

### 重复执行 new 和字段指令会缓存什么？

以 `new User()` 为例，[new 指令](src/interpreter/instructions/opcode_new.rs) 第一次执行时解析类并检查访问权限，把类下标记在调用类的常量池下标对应的位置。后续每次仍会检查初始化状态、分配独立的对象。

对 `a.age` 和 `b.age`，如果两条指令引用同一个常量池项，[实例字段指令](src/interpreter/instructions/opcode_field.rs) 只需查一次字段偏移量。每次读写仍然使用各自的对象 ID，检查接收者类型、访问权限和 `final` 写入限制。

假如 `Child.count` 继承自 `Parent`，[静态字段指令](src/interpreter/instructions/opcode_static.rs) 会缓存 `Parent` 的类下标和字段名。`getstatic` 每次都读取当前值，`putstatic` 每次都检查 `final` 写入权限。类初始化失败后，再次命中缓存也会抛出 `NoClassDefFoundError`。

[类型检查](src/interpreter/instructions/opcode_instanceof.rs) 直接读取已有类名或数组头里的维数和元素类型。例如 `int[][]` 的每个元素都是 `int[]` 对象，所以可以转成 `Object[]`，但不能转成 `Object[][]`。

### 加载一个类时会执行静态代码吗？

[类加载器](src/classloader/class_loader.rs) 的 `find_class` 只加载并缓存类信息。`init_class` 在首次主动使用时执行 `<clinit>`。例如 `Child.value` 继承自 `Parent`，读取它只初始化 `Parent`。之后执行 `new Child()` 才初始化 `Child`。

[ClassInitializationTest](jre/src/tomato/test/ClassInitializationTest.java) 验证静态字段读写、静态方法调用、`Class.forName` 的初始化参数、父类和默认接口方法的初始化顺序，以及静态代码抛出异常后再次访问该类的行为。Tomato 目前使用同一份类缓存，没有实现自定义类加载器隔离。

## 跟踪一次 Lambda 调用

[InvokeDynamicTest](jre/src/tomato/test/InvokeDynamicTest.java) 里有个加法器。同一行 Lambda 表达式可以创建两个加法器，分别记住不同的 `n`。

```java
static IntUnaryOperator adder(int n) {
    return x -> x + n;
}

IntUnaryOperator one = adder(1);
IntUnaryOperator two = adder(2);
one.applyAsInt(40);  // 41
two.applyAsInt(40);  // 42
```

```sh
javap -classpath bin/tomato-tests.jar -p -v tomato.test.InvokeDynamicTest
cargo run --locked -- -Xmx256k -verbose:gc tomato/test/InvokeDynamicTest
```

1. 在 `javap` 输出中找到 `adder`。指令 `invokedynamic` 的描述符是 `(I)Ljava/util/function/IntUnaryOperator;`。这里传入的是 `n`，返回的是一个接口实例。参数 `x` 要等调用 `applyAsInt` 时才传入。
2. 第一次执行时，[解释器](src/interpreter/instructions/opcode_invokedynamic.rs) 根据常量池和 `BootstrapMethods` 找到引导方法。[Lambda 链接代码](src/classloader/lambda.rs) 生成一个实现 `IntUnaryOperator` 的类，解释器用类下标、方法下标和指令位置 `pc` 标识调用点。再次执行同一条指令会复用链接结果，两个重载方法即使在相同的 `pc` 创建 Lambda，也各自链接。
3. 每次执行 `adder` 都把当前的 `n` 写入新对象的 `arg$0` 字段。调用 `applyAsInt` 时，生成的转发方法读出 `arg$0`，再把它和 `x` 一起传给 `javac` 生成的 `lambda$...` 方法。捕获对象引用时，GC 像扫描普通实例字段一样追踪它们。

目前支持 Java 8 `LambdaMetafactory.metafactory` 和 `altMetafactory`，覆盖方法引用、装箱拆箱、基本类型拓宽、标记接口和桥接方法。暂不支持任意自定义引导方法、可变调用点和 Lambda 序列化。遇到不支持的引导方法会抛出 `BootstrapMethodError`。

## 运行多线程示例

直接调用 `run()` 会在当前线程执行。调用 `Thread.start()` 时，JDK 通过 [Native 方法 start0](src/native/native_thread.rs) 创建入口栈帧。[Threads::start](src/runtime/threads.rs) 启动操作系统线程，由新线程执行目标对象的 `run()`。若有未捕获异常，Tomato 调用 JDK 的 `dispatchUncaughtException()`。退出前调用 `Thread.exit()` 清理线程组和线程局部变量。主线程退出后，进程等待其他非守护线程结束。

```sh
cargo run --locked -- tomato/test/OddEvenPrinter
cargo run --locked -- tomato/test/ThreadCounterDemo
cargo run --locked -- tomato/test/ThreadParkTest
python3 -B tests/thread_demos.py
```

[OddEvenPrinter](jre/src/tomato/test/OddEvenPrinter.java) 用两个 Runnable 交替打印 1 到 100。[差分脚本](tests/thread_demos.py) 分别运行 7 个 demo，比较 OpenJDK 和 Tomato 的输出。每个进程默认限时 10 秒，可通过 `--timeout` 调整。

[线程表和监视器](src/runtime/threads.rs) 按 Java 对象 ID 维护状态。同步方法退出时释放锁，异常导致栈帧弹出时也一样。线程争用某把对象锁时会标记这把锁。释放无人争用的锁时，解释器跳过共享条件变量的广播。下面几种调用在普通 Java 方法中对锁的影响不同。

| 调用 | 对锁和线程的影响 |
| --- | --- |
| `Thread.sleep(ms)` | 释放运行时锁，保留已持有的 Java 对象锁 |
| `obj.wait()` | 释放运行时锁和 `obj` 的全部重入层数，返回或抛出中断异常前先恢复持锁状态 |
| `obj.notify()` / `notifyAll()` | 唤醒一个或全部等待者，调用者继续持有对象锁，等待者需要重新竞争 |
| `LockSupport.park()` | 有许可时消耗许可并返回，否则等待唤醒或中断。等待期间保留 Java 对象锁，返回时保留中断标志 |
| `LockSupport.unpark(thread)` | 给目标线程一张许可，可以先于 `park()` 调用，多次发放最多保留一张 |
| `thread.join()` | Java 层循环检查 `isAlive()` 并调用 `wait()`，目标线程结束时唤醒等待者 |

[ThreadParkTest](jre/src/tomato/test/ThreadParkTest.java) 验证许可、中断、相对与绝对超时、`ReentrantLock` 竞争和定时线程池。普通方法执行 `park` 时会释放运行时锁。嵌套类初始化仍持有运行时锁，如果 `park` 需要阻塞，解释器会抛出 `UnsupportedOperationException`。

`synchronized native` 实例方法锁住接收者，静态方法锁住声明类的 `Class` 对象。等待监视器时线程会先交出运行时锁。正常返回或抛异常时，Tomato 释放本次调用取得的那一层锁。[SynchronizedNativeTest](jre/src/tomato/test/SynchronizedNativeTest.java) 通过两个线程竞争同一把锁，检查实例锁、类锁和重入时的异常释放。

## 在本机验证 HTTP

[LoopbackHttpTest](jre/src/tomato/test/LoopbackHttpTest.java) 用系统分配的临时端口，在同一个解释器里完成 TCP 连接、请求、响应和关闭。[ThreadSocketTest](jre/src/tomato/test/ThreadSocketTest.java) 在两个 Java 线程间收发数据。[SocketLifecycleTest](jre/src/tomato/test/SocketLifecycleTest.java) 检查读超时后的连接复用，以及关闭输出后仍可接收响应。[NioSocketTest](jre/src/tomato/test/NioSocketTest.java) 验证非阻塞接收、选择器唤醒、读写事件切换、直接缓冲区、半关闭和注销。四项都需要允许本地回环连接，NIO 用例还需要 Linux 版 Java 8 类库和 Unix 宿主。

```sh
cargo run --locked -- tomato/test/LoopbackHttpTest
cargo run --locked -- tomato/test/NioSocketTest
cargo run --locked -- tomato/test/ThreadSocketTest
cargo run --locked -- tomato/test/SocketLifecycleTest
```

[MyHttpServer2](jre/src/tomato/test/MyHttpServer2.java) 在一个线程里依次处理请求，返回中文页面并按 UTF-8 字节数设置 `Content-Length`。用下面的命令启动，在另一个终端执行 `curl -i http://127.0.0.1:8080/` 验证，按 Ctrl+C 停止服务。

```sh
cargo run --locked -- tomato/test/MyHttpServer2
```

### 本机 HTTPS 测试

[测试脚本](tests/https/run.py) 使用 Python 3、OpenSSL 和 JDK 工具生成临时证书，启动只监听 `127.0.0.1` 的 HTTPS 服务。先按上文配置完整的 Java 8 运行库。TLS 握手的计算量较大，推荐使用发布版。

```sh
cargo build --release --locked
install -m 755 target/release/tomato bin/tomato
python3 tests/https/run.py
```

OpenJDK 17 和 Tomato 各运行两次同一份 [Java 客户端](tests/https/HttpsProbe.java)。指定含测试证书的临时信任库时，两边都协商了 TLS 1.3，收到了 HTTP 200 和正文 `A`。使用各自默认信任库时，两边都拒绝了这张自签名证书。脚本不修改系统信任库。此项独立于 25 个框架用例。

## Full GC

Tomato 使用独立线程执行 **Stop the World（STW）全堆标记与压缩**。默认 Java 堆上限为 4 MiB。`-Xmx` 接受字节数或带 `k`、`m`、`g` 的整数，后缀不区分大小写。堆地址为 32 位，上限必须小于 4 GiB。这个限制只适用于 Java 堆，Rust 侧的元空间、线程栈和 GC 辅助数据另占内存。

```sh
cargo run --locked -- -Xmx256k -verbose:gc tomato/test/FullGcThreadTest
```

原版 JDK 的启动过程需要分配线程组、系统属性和类加载器等对象。实测 Corretto 8 在 64 KiB 和 128 KiB 堆上会在进入 `main` 前耗尽内存。这里用 256 KiB 演示回收。下面是一次运行中标准错误流里的第一条 GC 日志，具体数值会随运行环境和线程调度变化。

```text
[Full GC #1] 258928 -> 147248 bytes, Xmx=262144, live=2480, thread=tomato-full-gc
```

这次回收前堆里还剩 3,216 字节，下一次分配已经放不下了。GC 回收了 111,680 字节，保留了 2,480 个对象。日志中的 `thread` 是实际执行回收的线程名。

### 一次回收如何完成

1. **触发**。[分配器](src/runtime/heap.rs)只在分配时检查容量。对象恰好填满堆时，先写好对象头再触发回收。下一次分配将越界时，先回收再重试。Java 代码也可以用 `System.gc()` 主动请求一次回收。第一次请求会创建 `tomato-full-gc` 线程，后续请求复用该线程。
2. **读取当前栈和静态字段**。发起请求的线程持有 `Vm` 锁，[直接扫描](src/memory/gc.rs)自己的局部变量表、操作数栈和已加载 Class 的静态引用字段。它把这些对象 ID 和堆交给 GC 线程。平时执行 `getfield`、`new` 等指令时无需遍历栈，写静态字段时也只更新 Class 本身。
3. **暂停其他线程**。等待运行时锁、监视器或阻塞 I/O 的线程会暂时交出原栈。纯计算线程每隔 256 条字节码在[安全点](src/interpreter/instructions/op_code.rs)检查一次暂停请求。GC 线程拿到写锁后，直接扫描这些栈和因执行 `<clinit>` 暂停的外层栈。交出栈只移动 Rust 的 `Vec`，无需复制栈帧。
4. **广度优先标记**。[收集器](src/memory/gc.rs)把 GC Roots 中的引用加入队列，出队时沿实例引用字段和数组中的引用查找下一层对象。每个对象首次入队时就标记，因此循环引用不会导致重复遍历。
5. **压缩与恢复**。收集器按地址顺序把存活对象移到堆前部，更新 `address_map`，保留对象 ID，清零腾出的空间，然后交还堆并恢复执行。回收后仍放不下的分配会抛出 `OutOfMemoryError`。单个对象超过整个堆容量时直接抛出同一类型的异常。虚拟机启动时会预留一个异常实例，以便堆耗尽时仍能抛出异常。

### 哪些引用能让对象存活

GC Roots 包括各线程栈里的引用、静态引用字段、存活的线程对象、监视器、类镜像、字符串字面量，以及 Native 调用和多步分配暂时持有的对象。动态调用 `String.intern()` 登记的字符串如果失去其他强引用，可以被回收。

[FullGcThreadTest](jre/src/tomato/test/FullGcThreadTest.java) 的第一个用例把一个数组只留在等待线程的局部变量里。主线程反复分配对象触发 GC，再唤醒等待线程。等待线程要读回原值，还要确认自己重新持有对象锁。第二个用例让两个线程同时分配数组，分别校验计算结果。因此单独运行这个类会看到两行 `tomato/test/FullGcThreadTest passed`。

[FullGcTest](jre/src/tomato/test/FullGcTest.java) 还会在准备第二个方法参数、嵌套静态初始化和递归调用的最深处主动触发 GC，验证调用者栈上仍在使用的对象。

```sh
# 验证继承字段、循环引用、多维数组和压缩后的对象身份
cargo run --locked -- -Xmx256k tomato/test/FullGcTest

# 用存活对象填满小堆，捕获 OutOfMemoryError 后再次分配
cargo run --locked -- -Xmx256k tomato/test/FullGcRecoveryTest
```

## 运行和增加回归测试

[测试总入口](jre/src/tomato/test/Test.java) 依次调用各个 Java 用例。[Result.report](jre/src/tomato/test/Result.java) 使用 `System.out.println` 在标准输出中逐行打印测试状态，例如 `tomato/test/Test99 passed`。以下命令列出失败项并汇总结果。

```sh
mkdir -p target
cargo run --locked -- tomato/test/Test > target/java-tests.log
LC_ALL=C awk '
  /^tomato\/test\/[^ ]+ passed$/ { passed++ }
  /^tomato\/test\/[^ ]+ failed$/ { failed++; print }
  END { printf "%d passed, %d failed\n", passed, failed }
' target/java-tests.log
```

当前实测 **1556 条结果，1556 通过，0 失败**。其中 [ComparisonMatrixTest](jre/src/tomato/test/ComparisonMatrixTest.java) 记录 328 组输入，[RegexMatrixTest](jre/src/tomato/test/RegexMatrixTest.java) 记录 14 种规则与 14 个输入的 196 个组合，[TypeMatrixTest](jre/src/tomato/test/TypeMatrixTest.java) 检查 14 个值和 14 种目标类型的 196 个组合。[ReflectArrayMatrixTest](jre/src/tomato/test/ReflectArrayMatrixTest.java) 用 16 种元素类型和 25 组维度检查反射创建的数组，包括零长度、负长度和元素本身为数组的情况。同一个类名出现多次，代表该类返回了多次测试结果。单个用例失败时程序仍可能以 0 退出，请同时核对结果总数和失败数。

[JdkRuntimeTest](jre/src/tomato/test/JdkRuntimeTest.java) 检查子线程继承变量、两个线程同时调用 `ConcurrentHashMap.merge`、`Random.ints`、UTF-16BE 编码、反射数组类型拓宽和构造器异常包装。

[MethodDispatchTest](jre/src/tomato/test/MethodDispatchTest.java) 覆盖跨包重写、多层继承、接口默认方法和访问权限。父类的包级方法不会被其他包的同名方法直接重写。如果同包的中间类将其重写为 `public`，跨包子类就能继续重写它。运行 `./bin/tomato tomato/test/MethodDispatchTest` 可单独查看这组结果。

用 [test_reports.py](tests/test_reports.py) 可以检查控制台输出。脚本使用构建好的 `bin/tomato` 和 `bin/tomato-tests.jar`，先运行 `Test` 和旧入口 `Test0`，再逐个启动带有结果检查的独立测试，核对类名和状态行数。两个总入口出现额外的标准输出时，脚本也会报错。默认检查 206 个独立入口，增加 `--loopback` 后还会检查四个需要本机端口的测试。

```sh
python3 tests/test_reports.py
```

常用类用例各有独立入口。可以用 `cargo run --locked -- tomato/test/BigDecimalTest` 单独检查金额舍入和科学计数法输出。其他例子包括 [HashMap 的哈希冲突](jre/src/tomato/test/HashMapTest.java)、[内存流的读写和 EOF 异常](jre/src/tomato/test/DataStreamTest.java)、[对象浅拷贝](jre/src/tomato/test/ObjectCloneTest.java)和[浮点特殊值](jre/src/tomato/test/MathSpecialValuesTest.java)。

[文件测试](jre/src/tomato/test/FileTest.java) 在系统临时目录中独占创建文件，测试结束时删除。运行时需要临时目录的写权限。普通回归不监听端口。

### 新增用例

测试结果由 Java 代码显式报告。`ireturn` 只传递返回值，普通方法即使返回相同的整数也不会触发打印。统一入口用 `Result.report` 打印每次调用的结果。独立入口可以用 `Result.check`，失败时先打印 `failed`，再抛出 `AssertionError`。

1. 在 `jre/src/tomato/test/` 下新建类，让 `test()` 返回 [Result.SUCCESS 或 Result.FAILED](jre/src/tomato/test/Result.java)。
2. 在 [Test.java](jre/src/tomato/test/Test.java) 中注册调用，例如 `report(99, new Test99().test());` 或 `reportTest("NullArrayAccess", NullArrayAccessTest.test());`。独立入口可参考 [BigDecimalTest.main](jre/src/tomato/test/BigDecimalTest.java) 中的 `Result.check("BigDecimalTest", test());`。
3. 重新编译 Java 部分，先单独运行新用例，再跑总入口，对比原有用例的结果。

Rust 侧还可以直接构造常量池和栈帧，验证普通 Java 源码不容易表达的字节码场景。

```sh
cargo test --locked
cargo test --locked --release
```

Rust 测试共 **67 条，全部通过**。[指令边界测试](tests/invalid_bytecode.rs) 检查空栈、Native 参数、未初始化的局部变量、宽类型槽被覆盖和不完整的跳转表。[类文件解析测试](src/classloader/class_loader.rs) 覆盖空类在每个字节位置被截断、常量池索引错误和异常表越界。[数组指令测试](tests/array_bytecode.rs) 覆盖截断指令、无效常量池索引、操作数不足，以及 8 组数组读写指令与 9 种元素类型的组合。[共享运行时测试](tests/shared_runtime.rs) 用两个 Rust 线程验证独立栈和共享数组，并检查持锁期间纯栈指令仍能执行。[动态调用测试](tests/invokedynamic.rs) 检查保留字节、截断的引导方法参数和每个调用点独立缓存链接错误的行为。其他集成测试覆盖[字段描述符](tests/field_descriptor.rs)、[常量池索引宽度](tests/ldc.rs)、[操作数栈的槽位宽度](tests/operand_stack.rs)和[宽指令及长跳转](tests/wide.rs)。

## 与 OpenJDK 做差分测试

在项目根目录运行 [tests/differential.py](tests/differential.py)。需要 Python 3、Cargo 和 JDK，已用 OpenJDK 17 验证。请先[安装配套的 Java 8 类库](#为什么有两个-jar)。脚本优先使用 `TOMATO_JAVA8_HOME` 指定的类库，未设置时沿用 `bin/lib/` 中已安装的 Java 8 类库。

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
| [ArithmeticProbe](tests/java/ArithmeticProbe.java) | int 和 long 的四则运算、取余、位运算和移位的实际值 | 220 |
| [RuntimeApiProbe](tests/java/RuntimeApiProbe.java) | 原子整数、引用和数组、锁重入、字符编码、字节序、CRC32、时区和货币、类加载器、资源读取、构造器、文件与目录、RuntimeMXBean、静态常量和受检异常 | 33 |
| [NetworkProbe](tests/java/NetworkProbe.java) | IPv4、IPv6、localhost、未解析的地址、库命名、线程组、Socket 选项和非法状态 | 14 |
| [AnnotationProbe](tests/java/AnnotationProbe.java) | 类、方法、参数和类型使用注解，默认值、代理、内部类与包对象 | 12 |
| [NioProbe](tests/java/NioProbe.java) | 400 组路径组合，以及目录权限、文件复制、通道读写、定位和截断等操作 | 414 |
| [ZipProbe](tests/java/ZipProbe.java) | 分块压缩与解压，覆盖空输入、压缩级别、原始 DEFLATE 流及异常 | 31 |
| [JarProbe](tests/launcher/JarProbe.java) | 从单独的应用 JAR 启动，检查类加载器、测试包隔离、清单、参数、资源、内部类和 JarFile 读取 | 14 |
| InvalidBytecode | 构造损坏的类文件、截断指令、错误的局部变量和 Native 调用，比较两边的 `ClassFormatError` 或 `VerifyError` 及退出码 | 30 |
| [AccessProbe](tests/launcher/access/AccessProbe.java) | 用旧版库编译调用方，再替换为收紧权限的新版库，核对字段、方法、反射分派、异常和类初始化 | 22 |
| [OperandProbe](tests/launcher/OperandProbe.java) | 对照窄整数截断、字段和方法返回类型、接口参数槽数、接口声明和实现缺失时的错误 | 17 |
| RegressionProbe | 从 Test.java 中提取直接调用的无参静态 int 测试，检查两边的返回码 | 283 |
| WideProbe | 临时生成超过 255 个局部变量和超过 32 KiB 跳转距离的方法，检查返回值 | 3 |
| [StandardStreamsProbe](tests/java/StandardStreamsProbe.java) | UTF-8 输入、对象输出、错误流和格式化，检查是否存在多余输出 | 4 |
| [UncaughtProbe](tests/java/UncaughtProbe.java) | 对比未捕获异常的整段堆栈，包含原因链和 suppressed 异常 | 1 |

这 **2218 项** 与统一入口有重叠，不能相加。遇到缺失或重复的输出、执行超时、异常退出或结果不同，脚本以非零状态退出。比如 `cmp/float/4/5` 表示比较浮点输入数组中下标为 4 和 5 的两个值。

如果本机有 Gson 2.9.0，可以再运行 [Gson 差分用例](tests/gson)。脚本仅将 Gson 的类加入临时 JAR，默认测试不依赖 Gson。额外 5 项覆盖流式读写、包含私有字段、数组和嵌套对象的 JSON 往返，以及非法字段值，共 **2223 项**。

```sh
python3 tests/differential.py --gson "$HOME/.m2/repository/com/google/code/gson/gson/2.9.0/gson-2.9.0.jar"
```

## 测过哪些框架和类库

在 macOS 上，Tomato 使用 Linux 版 Amazon Corretto 8 类库运行以下用例，并与 OpenJDK 17 比较结果。表中列出各组通过的检查。Spring Boot Web、Spring IoC 和数据库测试分别运行，其他 5 组共 25 项由同一脚本运行。点击场景名称可查看测试代码。

| 场景 | 实测框架和类库 | 验证了什么 | 通过 |
| --- | --- | --- | ---: |
| [Spring Boot Web](tests/frameworks/BootChecks.java) | Spring Boot 2.7.18、Spring MVC 5.3.39、Tomcat 9.0.83 | 内嵌 Tomcat 接收 3 次 HTTP 请求，核对状态码和参数对应的正文，关闭应用。见[复现步骤与启动限制](#运行-spring-boot-web) | 4/4 |
| [Spring IoC](tests/spring/SpringProbe.java) | Spring Framework 5.3.39 | 构造器注入、`@Autowired`、`@Configuration`、`@Bean`、单例与原型作用域、初始化与销毁 | 13/13 |
| [MySQL JDBC](tests/frameworks/JdbcChecks.java) | MySQL Connector/J 8.3.0 | TLS、中文、预编译参数、金额、日期、空值、SQL 异常恢复、关闭连接，另在临时表验证批处理和事务 | 13/13 |
| [MyBatis](tests/frameworks/ItemMapper.xml) | MyBatis 3.5.16 | Mapper 接口代理、注解查询、XML 的 `resultMap` 和 `<choose>` 两个分支 | 3/3 |
| [JSON](tests/frameworks/JsonChecks.java) | Gson 2.9.0、Jackson 2.17.2、Fastjson2 2.0.53、Hutool 5.8.38 | 含中文、换行和整数数组的对象序列化与反序列化，Jackson 流式解析 | 5/5 |
| [HTTP](tests/frameworks/NetChecks.java) | Apache HttpClient 4.5.13、HttpCore 4.4.13、OkHttp 3.14.9、Okio 1.17.5、Hutool 5.8.38 | 向本机服务发送 GET 请求，解析响应并核对中文正文 | 5/5 |
| [文件](tests/frameworks/FileChecks.java) | Apache Commons IO 2.15.0、Okio 1.17.5、Hutool 5.8.38 | UTF-8 文件读写、文件与流复制、路径规范化和扩展名提取 | 5/5 |
| [加解密与摘要](tests/frameworks/CryptoChecks.java) | Bouncy Castle 1.80、Java 8 JCE、Hutool 5.8.38、Apache Commons Codec 1.16.0 | 核对 AES-128 加密和解密结果、SHA-256 摘要 | 5/5 |
| [Excel](tests/frameworks/ExcelChecks.java) | Apache POI 5.2.5、JExcelAPI 2.6.12、Hutool 5.8.38 | 读写 XLS、XLSX，核对中文和数值单元格，解析 `AA42` 地址 | 5/5 |

Excel 组还让 OpenJDK 重新打开 Tomato 写出的 4 份工作簿，核对工作表名、中文和数值。HTTP 组只访问 `127.0.0.1`，TLS 握手和证书校验见[本机 HTTPS 测试](#本机-https-测试)。这些结果只覆盖表中操作，测试脚本会合并依赖到临时 JAR，未验证多 JAR 类路径。

### 复测 25 个框架用例

先按[运行库说明](#为什么有两个-jar)配齐 Java 8 类库。JCE 用例需要加密提供者，Apache HttpClient 和 OkHttp 在发送明文请求前也会初始化 TLS 组件。以下命令在项目根目录执行。

```sh
cargo build --release --locked --bin tomato

# 首次运行时，从 Maven Central 下载本地缺少的依赖
python3 tests/frameworks/run.py --tomato target/release/tomato --download

# 依赖已缓存后，可离线复测指定组
python3 tests/frameworks/run.py --tomato target/release/tomato --group Json Excel
```

每项用例都要求两个进程正常退出，且标准输出逐行一致。日志保存在 `target/framework-results/`。详见[逐项结果与依赖说明](tests/frameworks/README.md)。这 25 项独立于 `Test.java` 和差分测试，Spring IoC 由下面的差分命令单独运行。

### MySQL JDBC 和 MyBatis

[测试脚本](tests/frameworks/jdbc.py) 将 [Java 程序](tests/frameworks/JdbcChecks.java)、[XML 映射](tests/frameworks/ItemMapper.xml) 和依赖打进同一个临时 JAR，分别交给 OpenJDK 和 Tomato 执行。测试会实际连接 MySQL，核对查询结果和异常，再比较两边的通过记录。它独立于上面的 25 项测试。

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

Tomato 可以运行 Spring Framework 5.3.39 的编程式和注解式 IoC 示例。[SpringProbe](tests/spring/SpringProbe.java) 先验证构造器注入与生命周期，再显式注册配置类，检查私有字段注入和配置增强后的单例行为。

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

脚本把 Spring 类和 `META-INF/spring.factories` 加入临时的 `tomato-tests.jar`，不会覆盖 `bin/` 下的运行库。`SpringProbe: 13 matched` 表示 13 项都与 OpenJDK 一致。加上默认用例共 **2231 项**，同时传入 `--gson` 时共 **2236 项**。

JDK 的系统类加载器和运行时生成的代理类共用现有类表。测试使用默认的 `@Configuration`，由 Spring 通过 CGLIB 增强配置类。直接调用配置对象的 `@Bean` 方法也会返回容器里的单例。这 13 项只覆盖 IoC 场景，未验证通用 AOP。组件扫描和 Web 启动见[运行 Spring Boot Web](#运行-spring-boot-web)。非 Web 应用还单独验证过读取 `application.properties` 和执行 `CommandLineRunner`。

## 运行性能基准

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

同样处理 65,536 个整数，为什么复制快了这么多，求和却没变快？[`System.arraycopy`](src/native/native_system.rs) 检查完类型和范围后，可以让堆直接复制整段基本类型数据。求和仍要逐个执行数组读取、加法和循环跳转。静态调用和递归则受益于[方法查找缓存和栈帧内存复用](#每次调用方法都要用方法名查表吗)。

按同样的几何平均口径，新版 Tomato 的耗时是 OpenJDK 纯解释模式（`-Xint`）的 **9.95 倍**，是默认模式的 **184.68 倍**。默认模式下，JIT 可以内联方法或消除部分计算。这些倍数只描述表中的 10 个任务，不能直接推算 Web 服务的吞吐量。

### 在本机复测

先按[快速运行](#快速运行)准备好 `bin/` 里的运行库。在项目根目录运行[对照脚本](tests/benchmark/compare.py)，它会构建当前版本的 Tomato，用 `javac --release 8` 编译一次测试程序，再分别交给 Tomato 和 OpenJDK 的两种模式运行。

```sh
# 9 个基础任务和启动时间
python3 tests/benchmark/compare.py

# 本地已有 Gson 2.9.0 时，运行表中全部任务
python3 tests/benchmark/compare.py --gson "$HOME/.m2/repository/com/google/code/gson/gson/2.9.0/gson-2.9.0.jar"
```

[基础任务](tests/benchmark/Compare.java)和 [Gson 任务](tests/benchmark/GsonBench.java)各预热至少 350 毫秒，再采 7 轮。每轮重复完整任务至少 20 毫秒，用总时间除以完成次数。每种模式启动 3 个进程，先取各进程的中位数，再取三个中位数的中位数。`startup` 从创建进程计到空主程序退出，预跑一次后取 9 次中位数。

脚本输出的 `vs Xint` 和 `vs JIT` 分别是当前 Tomato 耗时除以两种 OpenJDK 模式的耗时。每次运行都会覆盖 `target/benchmark.csv`，比较版本前请另存原始数据。

旧版 `4fd3a095` 尚未包含对照脚本。要复测优化前后的差距，可以在单独的目录检出旧版，复制 `ea518743` 的 `tests/benchmark/` 和同一套 `bin/` 运行库，再从旧版项目根目录执行相同命令。脚本会重新编译该目录下的 Rust 源码。

### 快速测量单次迭代

```sh
python3 tests/benchmark/run.py
```

[基准脚本](tests/benchmark/run.py) 默认构建 release 版本，也可以用 `--tomato bin/tomato` 指定已有程序。[Java 程序](tests/benchmark/Benchmark.java) 分别测量整数运算、静态调用、对象分配与字段读取。每项预热一次，再测 5 轮，每轮循环 20,000 次，报告中位数，单位为**纳秒／次迭代**。可用 `--rounds 100000 --samples 7` 增加采样量。

## 当前边界

[Unsafe](src/native/native_unsafe.rs) 支持查询布局，以及对 int、long 和引用类型的实例字段和数组元素做读写与 CAS。原子性由现有的运行时锁保证。`java.nio.Bits` 可通过 `allocateMemory`、`putLong`、`getByte` 和 `freeMemory` 判断字节序。堆外缓冲区使用虚拟地址，单独设有与 `-Xmx` 等大的总容量限制，不暴露宿主机指针。

Tomato 面向 Java 8 字节码的学习和实验。支持按主类名或应用 JAR 启动。未绑定的 Native 方法会抛出 `UnsatisfiedLinkError`。暂未实现旧式 `jsr` / `ret` 子例程。读取常量池、方法体或异常表时遇到文件截断，类加载器会报告 `ClassFormatError`。遇到未知操作码、算术指令空栈或读取未初始化的局部变量时，解释器会报告 `VerifyError`，附带方法名和字节码偏移。当前只在执行时检查部分指令，尚无完整的字节码验证器。损坏的类文件仍可能触发 Rust `panic`，请用小型、可信的程序进行实验。

[异常堆栈](src/native/native_throwable.rs) 支持获取 Java 调用帧、源码文件和行号，未捕获异常输出到标准错误。Native 调用没有独立 Java 栈帧。

每个[解释器栈](#捕获栈溢出后继续递归)的上限固定为 1024 个 Java 栈帧。类初始化使用的嵌套栈单独计数。`-Xmx` 只控制 Java 堆大小，暂不支持用 `-Xss` 调整栈大小。

线程支持覆盖启动、状态查询、守护线程、子线程异常处理、睡眠、等待、唤醒、中断、限时 join、同步块以及实例和静态同步方法。线程组支持查询、继承和显式指定，尚未实现完整的组内线程管理。共享堆和元空间的访问目前由一把运行时锁串行化。尚未完整实现 Java 内存模型、线程组和 JUC。

类加载与初始化已分开，但目前仍通过运行时锁串行执行初始化。嵌套执行 `<clinit>` 时外层会一直持有运行时锁。此时执行 `wait`（含需要等待的 `join`）或竞争其他线程持有的监视器会抛出 `UnsupportedOperationException`。在静态初始化中执行长时间睡眠或阻塞 I/O 也会影响其他线程。

`ThreadLocal` 和 `InheritableThreadLocal` 由 JDK 管理。[AccessController.doPrivileged](src/native/native_access.rs) 支持 `PrivilegedAction` 和 `PrivilegedExceptionAction`，后者将受检异常包装为 `PrivilegedActionException`。Tomato 没有实现安全上下文或通用 JNI 动态库加载。

[`StrictMath` 的 20 个 Native 方法](src/native/native_math.rs) 使用 Rust 的浮点运算，单独处理了 `pow` 的特殊值和 `IEEEremainder` 的偶数舍入。部分函数使用容差验证，不保证与 JDK 8 的 fdlibm 逐位一致。

常用类的支持范围如下。

- [文件 IO](src/native/native_io.rs) 支持普通文件、目录、共享描述符、读写与追加。标准流由 JDK 创建，字符编解码走 JDK 的 `Charset`、`StreamDecoder` 和 `StreamEncoder`。在 Unix 上，`File` 和 NIO 共用系统的 `access` 权限检查。
- [NIO 网络](src/native/native_channel.rs) 支持 TCP 回环监听和服务端通道读写。Java 8 的 `EPollArrayWrapper` 通过宿主 `poll` 等待事件，等待时释放运行时锁。当前范围不包括客户端 `SocketChannel.connect`、UDP 和多缓冲区读写。
- [Unix NIO](src/native/native_nio.rs) 支持本地路径、普通文件复制和时间属性。JDK 的 `FileChannel` 与文件流共享描述符，支持读写、定位、追加和截断。暂不支持 Windows NIO、文件锁、内存映射、扩展属性、目录监听和批量缓冲区读写。
- [ZIP 压缩与解压](src/native/native_zip.rs) 支持常用的 DEFLATE 流。[ZipFile](src/native/native_zipfile.rs) 用于只读访问，测试覆盖 UTF-8 文件名及存储和压缩两种条目。Excel 示例使用 JDK 的 `java.awt.Color`，当前仅支持无图形界面的运行方式。
- [网络](src/native/native_socket.rs) 支持主机名解析、TCP 连接和读超时、常用套接字选项、端点查询与半关闭。普通 Java 方法中的解析、连接、接收和读写在释放运行时锁后执行。`ServerSocket(int)` 仍只监听 `127.0.0.1`。暂不支持反向 DNS。HTTPS 已验证本机的成功与拒绝路径，未覆盖所有证书类型、协议和密码套件。
- [反射](src/native/native_reflect.rs) 可以查询父类、直接接口、声明字段、方法、构造器和声明异常。只读查询不会执行目标类的静态初始化。[反射调用](src/native/native_access.rs) 支持字段和数组读写、方法调用、构造器、基本类型拓宽和目标异常包装。能读取嵌套类信息及签名属性，尚未完整支持注解解析和泛型反射。[启动属性](src/native/native_system.rs) 将 `sun.reflect.inflationThreshold` 设为 `Integer.MAX_VALUE`，让 JDK 持续使用 Native 反射入口，避免依赖 HotSpot 生成的特权访问器。
- `Random` 和 `ConcurrentHashMap` 直接使用 Java 8 实现。已验证顺序随机数流和并发计数，尚未验证全部并行流和并发集合操作。
- 日期测试覆盖 `Date`、`Instant`、`Duration`、闰日和时间进位。已验证 `SimpleDateFormat` 按 `Asia/Shanghai` 格式化 Unix 纪元。默认时区取自 `TZ` 或 `/etc/localtime` 的时区链接，无法识别链接时使用 UTC。
- 系统属性初始化默认使用 UTF-8 和 en_US。`System.getenv()` 可以读取启动 Tomato 的进程环境变量。GC 仍将弱引用的目标当作强引用，引用队列只支持显式操作。

Full GC 只回收 Java 堆，不卸载类。栈扫描按槽位中的引用判断存活，局部变量即使已不再使用，只要槽位尚未覆盖，对象仍可能保留到方法返回。暂未实现 Java 弱引用处理和终结器。

`instanceof`、`checkcast`、反射类型检查和引用数组赋值共用[类型兼容性判断](src/interpreter/instructions/opcode_instanceof.rs)。查询尚未加载的接口时只读取类文件。创建引用数组不会初始化元素类。`Array.newInstance` 支持指定多维长度，已有的元素数组维度也计入 255 维上限。[ArrayDescriptorTest](jre/src/tomato/test/ArrayDescriptorTest.java) 检查维度边界和 `Class.forName` 对非法数组描述符抛出的 `ClassNotFoundException`。

[`System.arraycopy`](src/native/native_system.rs) 先检查类型和范围，再整段复制同类型的一维基本类型数组，也支持同一数组内的重叠复制。跨数组复制引用时逐个检查，遇到不兼容的元素会保留已复制的前缀。

## 许可与联系

Tomato 项目代码采用 MIT 许可。Java 运行库和第三方代码的许可信息请查看各自的声明。

项目联系邮箱为 <kgagag@163.com>。
