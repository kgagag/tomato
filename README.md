# Tomato

Tomato 是一个用 Rust 从头实现的 Java 字节码解释器，目标是把 Java 8 程序从加载到执行的过程拆开来看。你可以从一行 Java 代码出发，跟着它走过常量池、栈帧和堆，最后找到执行这条指令的 Rust 函数。

例如，执行 `1 / 0` 时，解释器怎么知道应该跳到哪个 `catch`？下面用 [TryCatchTest01](jre/src/tomato/test/TryCatchTest01.java) 的字节码和异常表来追踪这次跳转。

## 快速运行

准备 Rust 稳定版工具链（含 Cargo）和 JDK（含 `javac`、`jar`、`javap`）。下面的命令在 macOS 上用 JDK 17 验证过，生成 Java 8 字节码。仓库已包含 JDK 8u131 的 `jre/lib/rt.jar`。

```sh
git clone https://gitee.com/dogqin/tomato.git
cd tomato
```

在项目根目录编译 Java 类库和测试程序。修改 Java 源码后，需要重新执行这一段。

```sh
mkdir -p bin target/java-classes
find jre/src -name '*.java' > target/java-sources.txt
javac -encoding UTF-8 -source 8 -target 8 \
  -bootclasspath jre/lib/rt.jar \
  -d target/java-classes @target/java-sources.txt
jar cf bin/rt-mod.jar -C target/java-classes .
cp jre/lib/rt.jar bin/
```

用 Cargo 编译并启动 Tomato，传入主类的 JVM 内部名称，包名用 `/` 分隔。

```sh
cargo run --locked -- tomato/test/TryCatchTest01
```

看到 `tomato/test/TryCatchTest01 passed` 就说明解释器已执行除法、捕获异常并返回成功。Windows 用户也可以用 JDK 8 和 Maven 在项目根目录运行 [build.bat](build.bat)，然后执行同一条 Cargo 命令。

### 为什么有两个 JAR？

[类加载器](src/classloader/class_loader.rs) 先在当前工作目录查找每个 JAR，找不到时再到 `bin/` 查找。加载类时按以下顺序搜索。

| 文件 | 内容 |
| --- | --- |
| `rt-mod.jar` | [项目改造的 Java 类](jre/src/java)和[区域缓存、UTF-8 流解码适配](jre/src/sun)，以及 [Java 测试程序](jre/src/tomato/test) |
| `rt.jar` | Java 8 标准库，提供其余类 |

如果改了 Java 代码却仍看到旧结果，检查项目根目录是否有旧的 `rt-mod.jar` 遮住了 `bin/` 下的新文件。Cargo 只负责编译 Rust 部分。

## 跟踪一次异常跳转

先看 `javac` 为 `TryCatchTest01.test()` 生成了什么。

```sh
javap -classpath bin/rt-mod.jar -c tomato.test.TryCatchTest01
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

在 Tomato 的指令日志里，可以看到同一方法的执行位置从 5 跳到了 10。第一列是十六进制操作码，第二列是十进制字节码偏移量。

```text
6c--5--"tomato/test/TryCatchTest01"--"test"--"()I"
4d--10--"tomato/test/TryCatchTest01"--"test"--"()I"
```

1. [`idiv`](src/interpreter/instructions/opcode_math.rs) 从操作数栈取出两个整数，发现除数为零，返回 `ArithmeticException`。
2. [解释器](src/interpreter/instructions/op_code.rs) 把错误交给 [异常分发器](src/exception.rs)。偏移量 5 落在保护区间 `[3, 7)`，而 `ArithmeticException` 是 `Exception` 的子类，因此命中这条记录。
3. 分发器清空当前帧的操作数栈，压入异常对象引用，把 `pc` 设为 10。`astore_2` 将异常引用存进局部变量表，随后执行 `catch` 块中的赋值。

如果当前方法没有匹配的处理器，分发器就弹出栈帧，带着同一个异常对象继续向上查找。调用者的 `pc` 可能已经指向下一条指令，所以 [栈帧](src/common/stack_frame.rs) 单独保留了 `instruction_pc`，用它判断调用指令是否位于 `try` 范围内。

## 运行时怎么组织

[Vm 和 JavaThread](src/runtime/vm.rs) 分别保存共享数据和线程私有数据。每个 JavaThread 持有自己的虚拟机栈，通过 `Arc<Mutex<Vm>>` 共享堆和元空间。纯栈指令无需获取运行时锁。类加载器递归执行 `<clinit>` 时复用外层对堆和元空间的借用，避免同一线程重复加锁。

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

## Full GC

默认堆上限为 4 MiB。把 `-Xmx` 写在主类前面，大小可以用字节数或 `k`、`m`、`g` 后缀表示，大小写均可。堆地址为 32 位，上限必须小于 4 GiB。用小堆和 `-verbose:gc` 可以观察每次回收前后的字节数、存活对象数和 GC 线程名。

```sh
cargo run --locked -- -Xmx64k -verbose:gc tomato/test/FullGcTest
cargo run --locked -- -Xmx64k -verbose:gc tomato/test/FullGcThreadTest
cargo run --locked -- -Xmx512k -verbose:gc tomato/test/Test
```

1. [分配器](src/runtime/heap.rs)在对象刚好填满堆，或下一次分配将超出上限时，唤醒独立的 `tomato-full-gc` 线程。第一次请求时才创建该线程，后续复用。单个对象超过整个堆的容量时直接抛出 `OutOfMemoryError`。
2. 分配线程持有运行时锁并等待回收。其余线程无法访问堆。[解释器](src/interpreter/instructions/op_code.rs)让纯计算线程每隔最多 256 条字节码交出读锁，GC 线程取得写锁后，所有 Java 线程暂停执行字节码。等待运行时锁或阻塞于 I/O 的线程不持有读锁。解释器循环不检查堆大小。
3. [收集器](src/memory/gc.rs)从各线程的栈引用、静态字段、存活线程、监视器、类镜像、字符串字面量和临时引用出发，用队列广度优先标记。只沿引用字段和引用数组向下查找。标记结束后按地址顺序压缩堆，更新 `address_map`，存活对象的 ID 保持不变。
4. 回收后若空间仍然不足，分配器抛出 `OutOfMemoryError`。启动时预留一个异常实例，供堆已满且无法再创建异常时使用。

[FullGcTest](jre/src/tomato/test/FullGcTest.java) 检查继承字段、循环引用、多维数组和对象身份。[FullGcThreadTest](jre/src/tomato/test/FullGcThreadTest.java) 检查等待线程的局部变量和两个线程同时分配的结果。[FullGcRecoveryTest](jre/src/tomato/test/FullGcRecoveryTest.java) 在不超过 4 MiB 的堆上主动耗尽空间，捕获异常并重新分配。

## 运行和增加回归测试

[测试总入口](jre/src/tomato/test/Test.java) 依次调用各个 Java 用例。测试结果单独成行写入标准错误，例如 `tomato/test/Test99 passed`。只看测试结果可用下面的命令。

```sh
mkdir -p target
cargo run --locked -- tomato/test/Test > /dev/null 2> target/java-tests.log
grep -aE '^tomato/test/[^ ]+ (passed|failed)$' target/java-tests.log
grep -ac ' passed$' target/java-tests.log
grep -ac ' failed$' target/java-tests.log
grep -a ' failed$' target/java-tests.log
```

当前实测 **1053 条结果，1053 通过，0 失败**。其中 [ComparisonMatrixTest](jre/src/tomato/test/ComparisonMatrixTest.java) 记录 328 组输入，[RegexMatrixTest](jre/src/tomato/test/RegexMatrixTest.java) 记录 14 种规则与 14 个输入的 196 个组合，[TypeMatrixTest](jre/src/tomato/test/TypeMatrixTest.java) 检查 14 个值和 14 种目标类型的 196 个组合。同一个类名出现多次，代表该类返回了多次测试结果。单个用例失败时程序仍可能以 0 退出，请同时核对结果总数和失败数。

常用类用例各有独立入口。可以用 `cargo run --locked -- tomato/test/BigDecimalTest` 单独检查金额舍入和科学计数法输出。其他例子包括 [HashMap 的哈希冲突](jre/src/tomato/test/HashMapTest.java)、[内存流的读写和 EOF 异常](jre/src/tomato/test/DataStreamTest.java)、[对象浅拷贝](jre/src/tomato/test/ObjectCloneTest.java)和[浮点特殊值](jre/src/tomato/test/MathSpecialValuesTest.java)。

[文件测试](jre/src/tomato/test/FileTest.java) 在系统临时目录中独占创建文件，测试结束时删除。运行时需要临时目录的写权限。普通回归不监听端口。

### 运行多线程示例

[Thread.start()](jre/src/java/lang/Thread.java) 通过 [Native 入口](src/native/native_thread.rs) 启动操作系统线程。每个线程独立执行 Java 栈上的字节码。主线程退出后，进程等待其他非守护线程结束。

```sh
cargo run --locked -- tomato/test/OddEvenPrinter
cargo run --locked -- tomato/test/ThreadCounterDemo
python3 -B tests/thread_demos.py
```

[OddEvenPrinter](jre/src/tomato/test/OddEvenPrinter.java) 用两个 Runnable 交替打印 1 到 100。[差分脚本](tests/thread_demos.py) 分别运行 7 个 demo，比较 OpenJDK 和 Tomato 的输出。每个进程默认限时 10 秒，可通过 `--timeout` 调整。

[线程表和监视器](src/runtime/threads.rs) 按 Java 对象 ID 维护状态。同步方法在栈帧退出时释放锁。普通方法中的 `wait` 会释放目标对象的全部重入层数，唤醒后先恢复锁再返回或抛出 `InterruptedException`。`sleep` 保留对象锁。两者等待期间均释放运行时锁。线程退出通知在同一套监视器中处理，支持多个 `join` 等待者。

### 在本机验证 HTTP

[LoopbackHttpTest](jre/src/tomato/test/LoopbackHttpTest.java) 用系统分配的临时端口，在同一个解释器里完成 TCP 连接、请求、响应和关闭。[ThreadSocketTest](jre/src/tomato/test/ThreadSocketTest.java) 在两个 Java 线程间收发数据。两项都需要允许本地回环连接。

```sh
cargo run --locked -- tomato/test/LoopbackHttpTest
cargo run --locked -- tomato/test/ThreadSocketTest
```

[MyHttpServer2](jre/src/tomato/test/MyHttpServer2.java) 提供中文示例页面，按 UTF-8 字节数设置 `Content-Length`。用下面的命令启动，在另一个终端执行 `curl -i http://127.0.0.1:8080/` 验证，按 Ctrl+C 停止服务。

```sh
cargo run --locked -- tomato/test/MyHttpServer2
```

### 新增用例

新增用例可参考 [NullArrayAccessTest](jre/src/tomato/test/NullArrayAccessTest.java)。

1. 在 `jre/src/tomato/test/` 下新建类，让 `test()` 返回 [Result.SUCCESS 或 Result.FAILED](jre/src/tomato/test/Result.java)。解释器在执行 `ireturn` 时识别这两个值并记录结果。
2. 为单独运行提供 `main` 方法，并在 [Test.java](jre/src/tomato/test/Test.java) 中注册一次调用。
3. 重新编译 Java 部分，先单独运行新用例，再跑总入口，对比原有用例的结果。

Rust 侧还可以直接构造常量池和栈帧，验证普通 Java 源码不容易表达的字节码场景。

```sh
cargo test --locked
cargo test --locked --release
```

Rust 测试共 **23 条，全部通过**。[共享运行时测试](tests/shared_runtime.rs) 用两个 Rust 线程验证独立栈和共享数组，并检查持锁期间纯栈指令仍能执行。其他集成测试覆盖[字段描述符](tests/field_descriptor.rs)、[常量池索引宽度](tests/ldc.rs)、[操作数栈的槽位宽度](tests/operand_stack.rs)和[宽指令及长跳转](tests/wide.rs)。

## 与 OpenJDK 做差分测试

在项目根目录运行 [tests/differential.py](tests/differential.py)。需要 Python 3、Cargo 和 JDK，已用 OpenJDK 17 验证。

```sh
python3 tests/differential.py
```

脚本先构建 Tomato，再在临时目录里编译一次 Java 8 字节码。OpenJDK 用自己的标准库运行测试类，Tomato 使用项目的运行库。两边从同一份 JAR 读取测试类，脚本按标识逐项比较输出。也可以用 `--tomato target/release/tomato` 指定已构建的程序。每个程序每组默认限时 30 秒，可用 `--timeout 60` 调整。

| 组别 | 比较内容 | 当前项数 |
|---|---|---:|
| ComparisonMatrixTest | 每对输入的六种关系运算结果，覆盖整数边界、正负零、无穷和 NaN | 328 |
| RegexMatrixTest | Matcher.reset 后的完整匹配结果，覆盖 Unicode、回溯引用、换行与零长度输入 | 196 |
| TypeMatrixTest | 强转、instanceof、反射类型检查，覆盖接口和多维数组 | 196 |
| [ArithmeticProbe](tests/java/ArithmeticProbe.java) | int 和 long 的四则运算、取余、位运算和移位的实际值 | 220 |
| RegressionProbe | 从 Test.java 中提取直接调用的无参静态 int 测试，检查两边的返回码 | 197 |
| WideProbe | 临时生成超过 255 个局部变量和超过 32 KiB 跳转距离的方法，检查返回值 | 3 |
| [StandardStreamsProbe](tests/java/StandardStreamsProbe.java) | UTF-8 输入、对象输出、错误流和格式化 | 4 |
| [UncaughtProbe](tests/java/UncaughtProbe.java) | 对比未捕获异常的整段堆栈，包含原因链和 suppressed 异常 | 1 |

这 **1145 项** 与统一入口有重叠，不能相加。遇到缺失或重复的输出、执行超时、异常退出或结果不同，脚本以非零状态退出。比如 `cmp/float/4/5` 表示比较浮点输入数组中下标为 4 和 5 的两个值。

如果本机有 Gson 2.9.0，可以再运行 [Gson 差分用例](tests/gson)。脚本仅将 Gson 的类加入临时 JAR，默认测试不依赖 Gson。额外 5 项覆盖流式读写、包含私有字段、数组和嵌套对象的 JSON 往返，以及非法字段值，共 **1150 项**。

```sh
python3 tests/differential.py --gson "$HOME/.m2/repository/com/google/code/gson/gson/2.9.0/gson-2.9.0.jar"
```

## 当前边界

Tomato 面向 Java 8 字节码的学习和实验。当前按主类名启动，尚未接通通用的 `-jar` 启动流程。未绑定的 Native 方法会抛出 `UnsatisfiedLinkError`。暂未实现 `invokedynamic` 和旧式 `jsr` / `ret` 子例程。未支持的指令仍可能触发 Rust `panic`，请用小型、可信的程序进行实验。

[异常堆栈](src/native/native_throwable.rs) 支持获取 Java 调用帧、源码文件和行号，未捕获异常输出到标准错误。Native 调用没有独立 Java 栈帧。

线程支持覆盖启动、状态查询、守护线程、子线程异常处理、睡眠、等待、唤醒、中断、限时 join、同步块以及实例和静态同步方法。共享堆和元空间的访问目前由一把运行时锁串行化。尚未完整实现 Java 内存模型、线程组和 JUC。

类加载和静态初始化仍然耦合。嵌套执行 `<clinit>` 时外层会一直持有运行时锁。此时执行 `wait`（含需要等待的 `join`）或竞争其他线程持有的监视器会抛出 `UnsupportedOperationException`。在静态初始化中执行长时间睡眠或阻塞 I/O 也会影响其他线程。

[ThreadLocal](jre/src/java/lang/ThreadLocal.java) 把值保存在当前 Thread 对象上，按 ThreadLocal 对象身份查找，供 `BigDecimal` 等类使用。`AccessController.doPrivileged(PrivilegedAction)` 只执行 Java 回调并传递返回值或异常，Tomato 没有实现安全上下文。

[`StrictMath` 的 20 个 Native 方法](src/native/native_math.rs) 使用 Rust 的浮点运算，单独处理了 `pow` 的特殊值和 `IEEEremainder` 的偶数舍入。部分函数使用容差验证，不保证与 JDK 8 的 fdlibm 逐位一致。

常用类的支持范围如下。

- [文件 IO](src/native/native_io.rs) 支持普通文件、目录、共享描述符、读写与追加。[StreamDecoder](jre/src/sun/nio/cs/StreamDecoder.java) 支持默认 UTF-8 和显式指定 UTF-8 名称的输入流。文件操作使用宿主机权限。[标准流](jre/src/java/lang/TomatoStreams.java) 支持 UTF-8 输入输出和错误输出，尚未接通 NIO 通道。
- [网络](src/native/native_socket.rs) 提供阻塞式 TCP 流。Tomato 的 `ServerSocket(int)` 只监听 `127.0.0.1`，客户端用 `Socket(String, int)` 连接。普通 Java 方法中的连接、接收和读写在释放运行时锁后执行。暂不支持超时配置或 TLS。
- [反射](src/native/native_reflect.rs) 可以查询父类、直接接口、声明字段、方法、构造器和声明异常。只读查询不会执行目标类的静态初始化。[反射调用](src/native/native_access.rs) 支持字段和数组读写、方法调用、构造器、基本类型拓宽和目标异常包装。能读取嵌套类信息及签名属性，尚未完整支持注解解析和泛型反射。
- [Random](jre/src/java/util/Random.java) 使用 Java 8 的 48 位种子算法，覆盖常用取值方法，未提供流式 API。[ConcurrentHashMap](jre/src/java/util/concurrent/ConcurrentHashMap.java) 用 HashMap 实现单线程缓存的常用操作，不提供并发保证。
- 日期测试覆盖 `Date`、`Instant`、`Duration`、闰日和时间进位。`Calendar`、`SimpleDateFormat` 仍依赖 `Unsafe`，部分跨日或跨年操作会触发 `invokedynamic`。
- 系统属性初始化默认使用 UTF-8 和 en_US。区域缓存保留强引用，引用队列只支持显式操作。

Full GC 只回收 Java 堆，不卸载类。线程在访问共享数据时更新栈引用快照，纯计算期间已丢弃的引用可能多保留到下一次更新。暂未实现 Java 弱引用处理和终结器。

`instanceof`、`checkcast`、反射类型检查和引用数组赋值共用[类型兼容性判断](src/interpreter/instructions/opcode_instanceof.rs)。查询尚未加载的接口时只读取类文件。创建引用数组不会初始化元素类。`System.arraycopy` 遇到不兼容的元素时保留已复制的前缀。

## 许可与联系

Tomato 项目代码采用 MIT 许可。Java 运行库和第三方代码的许可信息请查看各自的声明。

项目联系邮箱为 <kgagag@163.com>。
