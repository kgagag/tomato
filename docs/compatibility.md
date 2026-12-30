# 兼容性与限制

[Tomato](../README.md) · 简体中文 | [English](compatibility.en.md)

[框架和类库](#测过哪些框架和类库) · [当前边界](#当前边界) · [回归测试](testing.md#本地回归结果)

## 测过哪些框架和类库

在 macOS 上，Tomato 使用 Linux 版 Amazon Corretto 8 类库运行以下用例，并与 OpenJDK 17 比较结果。表中列出各组通过的检查。Spring Boot Web、Spring IoC、MySQL、Netty 和 Redis 测试分别运行，其他 5 组共 25 项由同一脚本运行。点击场景名称可查看测试代码。

| 场景 | 实测框架和类库 | 验证了什么 | 通过 |
| --- | --- | --- | ---: |
| [Spring Boot Web](../tests/frameworks/BootChecks.java) | Spring Boot 2.7.18、Spring MVC 5.3.39、Tomcat 9.0.83、Jackson 2.17.2 | HTTP、JSON 订单、异常处理、缓存与关闭。见[复现步骤](web.md#运行-spring-boot-web) | 每个虚拟机 13/13 |
| [Spring Boot 接入 Redis](../tests/frameworks/RedisOrderStore.java) | Spring Data Redis 2.7.18 搭配 Jedis 3.9.0 或 Lettuce 6.3.2.RELEASE | 两边分别运行 Web 测试，双向互读序列化订单，验证跨进程缓存命中和失效 | 每种配置 38/38 |
| [Spring IoC](../tests/spring/SpringProbe.java) | Spring Framework 5.3.39 | 构造器注入、`@Autowired`、`@Configuration`、`@Bean`、单例与原型作用域、初始化与销毁 | 13/13 |
| [MySQL JDBC](../tests/frameworks/JdbcChecks.java) | MySQL Connector/J 8.3.0 | TLS、中文、预编译参数、金额、日期、空值、SQL 异常恢复、关闭连接，另在临时表验证批处理和事务 | 13/13 |
| [MyBatis](../tests/frameworks/ItemMapper.xml) | MyBatis 3.5.16 | Mapper 接口代理、注解查询、XML 的 `resultMap` 和 `<choose>` 两个分支 | 3/3 |
| [Netty](../tests/frameworks/NettyChecks.java) | Netty 4.1.109.Final | 缓冲区、编解码、定时任务、多连接、双端回显 | 每种模式 9/9 |
| [Lettuce](../tests/frameworks/LettuceChecks.java) | Lettuce 6.3.2.RELEASE | 字符串、哈希、事务、异步命令、响应式读取 | 每种模式 8/8 |
| [Redisson](../tests/frameworks/RedissonChecks.java) | Redisson 3.27.2 | 默认编解码器、Map、原子计数、锁重入和竞争 | 每种模式 9/9 |
| [Redis](testing.md#redis-和-jedis) | Jedis 3.9.0、Redis 8.8.0 | 字符串、自动过期、哈希、事务、WATCH、连接池、断线重连、两个虚拟机互读 Java 对象 | 16/16 |
| [JSON](../tests/frameworks/JsonChecks.java) | Gson 2.9.0、Jackson 2.17.2、Fastjson2 2.0.53、Hutool 5.8.38 | 含中文、换行和整数数组的对象序列化与反序列化，Jackson 流式解析 | 5/5 |
| [HTTP](../tests/frameworks/NetChecks.java) | Apache HttpClient 4.5.13、HttpCore 4.4.13、OkHttp 3.14.9、Okio 1.17.5、Hutool 5.8.38 | 向本机服务发送 GET 请求，解析响应并核对中文正文 | 5/5 |
| [文件](../tests/frameworks/FileChecks.java) | Apache Commons IO 2.15.0、Okio 1.17.5、Hutool 5.8.38 | UTF-8 文件读写、文件与流复制、路径规范化和扩展名提取 | 5/5 |
| [加解密与摘要](../tests/frameworks/CryptoChecks.java) | Bouncy Castle 1.80、Java 8 JCE、Hutool 5.8.38、Apache Commons Codec 1.16.0 | 核对 AES-128 加密和解密结果、SHA-256 摘要 | 5/5 |
| [Excel](../tests/frameworks/ExcelChecks.java) | Apache POI 5.2.5、JExcelAPI 2.6.12、Hutool 5.8.38 | 读写 XLS、XLSX，核对中文和数值单元格，解析 `AA42` 地址 | 5/5 |

Excel 组还让 OpenJDK 重新打开 Tomato 写出的 4 份工作簿，核对工作表名、中文和数值。HTTP 组只访问 `127.0.0.1`，TLS 握手和证书校验见[本机 HTTPS 测试](runtime.md#本机-https-测试)。这些结果只覆盖表中操作，测试脚本会合并依赖到临时 JAR，未验证多 JAR 类路径。

[复测 25 个框架用例](testing.md#复测-25-个框架用例) · [MySQL JDBC 和 MyBatis](testing.md#mysql-jdbc-和-mybatis) · [Spring IoC](testing.md#运行-spring-ioc)

## 当前边界

[运行时改造提案](runtime-hardening.md)记录了堆原子访问的约束和 A/B 实验结果。可运行 `./test.sh --only bench-heap` 复测。[JIT 循环安全点](jit.md#循环遇到-gc-怎么办)支持从保存的槽位中识别引用。单帧可以直接恢复机器码，内联或跨方法的多层现场先还原成 Java 栈帧。

### 字节码与异常

Tomato 面向 Java 8 字节码的学习和实验。支持按主类名或应用 JAR 启动。未绑定的 Native 方法会抛出 `UnsatisfiedLinkError`。暂未实现旧式 `jsr` / `ret` 子例程。

类注册前，[验证器](../src/classloader/verifier/mod.rs) 会检查所有方法体，包括从未调用的方法。它检查指令边界、操作数栈和局部变量类型、构造方法调用、异常处理器及 Java 8 的 `StackMapTable`。类文件结构损坏可能触发 `ClassFormatError`。控制流或类型不一致时会报告 `VerifyError`，带有方法名和字节码偏移。

自定义加载器尚未解析的引用类型等情况仍有检查盲区。请用可信程序实验，不能靠这套验证器安全运行不可信的类文件。

[异常堆栈](../src/native/java/lang/throwable.rs) 支持获取 Java 调用帧、源码文件和行号，未捕获异常输出到标准错误。Native 调用没有独立 Java 栈帧。

每个[解释器栈](runtime.md#捕获栈溢出后继续递归)的上限固定为 1024 个 Java 栈帧。类初始化使用的嵌套栈单独计数。`-Xmx` 只控制 Java 堆大小，暂不支持用 `-Xss` 调整栈大小。

### 线程与类初始化

线程支持覆盖启动、状态查询、守护线程、子线程异常处理、睡眠、等待、唤醒、中断、限时 join、同步块以及实例和静态同步方法。线程组支持查询、继承和显式指定，尚未实现完整的组内线程管理。每个 Java 线程都有自己的栈、解析缓存和[本地分配区（TLAB）](../src/runtime/heap.rs)。小对象优先在本线程的分配区内分配。多个线程可以并行读写普通实例字段和数组元素，无需争用整台虚拟机的一把锁。静态字段各自加锁。JUC 支持仍不完整。

[Java 内存模型实现](runtime-hardening.md#2-字段可见性和类初始化)覆盖监视器、线程启动与终止、中断、类初始化和字段发布。解释器对普通实例的 32/64 位数值字段使用 Acquire 读、Release 写，对同类型的 `volatile` 和 `final` 字段使用顺序一致的原子操作。解释器和 JIT 在构造器退出时处理 `final` 冻结。[并发测试](runtime.md#java-内存模型与对象终结)尚未覆盖所有目标架构。

每个类单独记录初始化状态。执行 `<clinit>` 的线程可以递归访问本类，其他需要初始化该类的线程等待结果。无关的类可以并行初始化。默认 Full GC 会暂停全部 Java 工作线程。详见[运行时说明](runtime.md#运行时怎么组织)和[并发测试](../tests/concurrency/ConcurrentProbe.java)。

`ThreadLocal` 和 `InheritableThreadLocal` 由 JDK 管理。[AccessController.doPrivileged](../src/native/native_access.rs) 支持 `PrivilegedAction` 和 `PrivilegedExceptionAction`，后者将受检异常包装为 `PrivilegedActionException`。Tomato 没有实现安全上下文或通用 JNI 动态库加载。

### 内存、类型与数组

[Unsafe](../src/native/sun/misc/unsafe.rs) 支持八种基本类型和引用的字段与数组读写。普通读写可以按本机字节序跨基本类型数组元素访问，例如从 `byte[]` 读取 `short`。CAS 支持对齐的 `int`、`long` 和引用。堆外缓冲区使用 32 位虚拟地址，支持分配、扩缩容、复制和释放，总容量单独限制为 `-Xmx`。`monitorEnter` 等方法与 `synchronized` 共用监视器。Java 8 的 `defineAnonymousClass` 尚未实现。详见 [Native 清单和 Unsafe 测试](testing.md#native-清单与-unsafe-测试)。

[两种收集器](usage.md#选择垃圾收集器)都只回收 Java 堆，不卸载类。即使开启并发 GC，采集所有线程的调用栈仍需要全局安全点。栈扫描按槽位中的引用判断存活，局部变量即使已不再使用，只要槽位尚未覆盖，对象仍可能保留到方法返回。[引用处理](runtime.md#full-gc)支持弱引用、虚引用和引用队列。软引用在显式 GC 时保留，在堆分配遇到容量限制时按可达性清理。Java 8 的 `ReferenceHandler` 负责入队和执行 `Cleaner`，包括释放不再使用的直接缓冲区。`System.runFinalization()` 可协助处理[已经入队的终结任务](runtime.md#java-内存模型与对象终结)。

`instanceof`、`checkcast`、反射类型检查和引用数组赋值共用[类型兼容性判断](../src/interpreter/instructions/opcode_instanceof.rs)。查询尚未加载的接口时只读取类文件。创建引用数组不会初始化元素类。`Array.newInstance` 支持指定多维长度，已有的元素数组维度也计入 255 维上限。[ArrayDescriptorTest](../jre/src/tomato/test/ArrayDescriptorTest.java) 检查维度边界和 `Class.forName` 对非法数组描述符抛出的 `ClassNotFoundException`。

[`System.arraycopy`](../src/native/java/lang/system.rs) 先检查类型和范围，支持同一数组内的重叠复制。确认两端元素类型相同时可直接复制。跨类型复制引用时逐个检查，遇到不兼容的元素会保留已复制的前缀。

### 标准库

[`StrictMath` 的 20 个 Native 方法](../src/native/java/lang/math.rs) 使用 Rust 的浮点运算，单独处理了 `pow` 的特殊值和 `IEEEremainder` 的偶数舍入。部分函数使用容差验证，不保证与 JDK 8 的 fdlibm 逐位一致。

- [文件 IO](../src/native/java/io/io.rs) 支持普通文件、目录、共享描述符、读写与追加。标准流由 JDK 创建，字符编解码走 JDK 的 `Charset`、`StreamDecoder` 和 `StreamEncoder`。在 Unix 上，`File` 和 NIO 共用系统的 `access` 权限检查。
- [NIO 网络](../src/native/sun/nio/channel.rs) 支持 TCP 回环监听、客户端阻塞与非阻塞连接、多缓冲区读写。Java 8 的 `EPollArrayWrapper` 通过宿主 `poll` 等待事件。[Netty 测试](../tests/frameworks/NettyChecks.java)覆盖同一台虚拟机内的客户端和服务端通信。UDP 通道支持单播、非阻塞接收和选择器事件，暂不支持组播和 UDP 多缓冲区读写。
- [Unix NIO](../src/native/sun/nio/nio.rs) 支持本地路径、普通文件复制和时间属性。JDK 的 `FileChannel` 与文件流共享描述符，支持多缓冲区读写、定位、追加和截断。暂不支持 Windows NIO、文件锁、内存映射、扩展属性和目录监听。
- [ZIP 压缩与解压](../src/native/java/util/zip.rs) 支持常用的 DEFLATE 流。[ZipFile](../src/native/java/util/zipfile.rs) 用于只读访问，测试覆盖 UTF-8 文件名及存储和压缩两种条目。Excel 示例使用 JDK 的 `java.awt.Color`，当前仅支持无图形界面的运行方式。
- [网络](../src/native/java/net/socket.rs) 支持主机名解析、TCP 连接和读超时、常用套接字选项、端点查询与半关闭。解析、连接、接收和读写前会向 GC 登记当前线程持有的引用。`ServerSocket(int)` 仍只监听 `127.0.0.1`。暂不支持反向 DNS。HTTPS 已验证本机的成功与拒绝路径，未覆盖所有证书类型、协议和密码套件。
- [反射](../src/native/java/lang/reflect.rs) 可以查询父类、直接接口、声明字段、方法、构造器和声明异常。只读查询不会执行目标类的静态初始化。[反射调用](../src/native/native_access.rs) 支持字段和数组读写、方法调用、构造器、基本类型拓宽和目标异常包装。能读取嵌套类信息及签名属性，尚未完整支持注解解析和泛型反射。[启动属性](../src/native/java/lang/system.rs) 将 `sun.reflect.inflationThreshold` 设为 `Integer.MAX_VALUE`，让 JDK 持续使用 Native 反射入口，避免依赖 HotSpot 生成的特权访问器。
- `Random` 和 `ConcurrentHashMap` 直接使用 Java 8 实现。已验证顺序随机数流和并发计数，尚未验证全部并行流和并发集合操作。
- 日期测试覆盖 `Date`、`Instant`、`Duration`、闰日和时间进位。已验证 `SimpleDateFormat` 按 `Asia/Shanghai` 格式化 Unix 纪元。默认时区取自 `TZ` 或 `/etc/localtime` 的时区链接，无法识别链接时使用 UTC。
- 系统属性初始化默认使用 UTF-8 和 en_US。`System.getenv()` 可以读取启动 Tomato 的进程环境变量。
