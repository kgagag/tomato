# Tomato JVM 运行机制

[Tomato](../README.md) · 简体中文 | [English](runtime.en.md)

按[快速运行](../README.md#快速运行)完成构建后，在项目根目录执行本文命令。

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

1. [`idiv`](../src/interpreter/instructions/opcode_math.rs) 从操作数栈取出两个整数，发现除数为零，返回 `ArithmeticException`。
2. [解释器](../src/interpreter/instructions/op_code.rs) 把错误交给 [异常分发器](../src/exception.rs)。偏移量 5 落在保护区间 `[3, 7)`，而 `ArithmeticException` 是 `Exception` 的子类，因此命中这条记录。
3. 分发器清空当前帧的操作数栈，压入异常对象引用，把 `pc` 设为 10。`astore_2` 将异常引用存进局部变量表，随后执行 `catch` 块中的赋值。

如果当前方法没有匹配的处理器，分发器就弹出栈帧，带着同一个异常对象继续向上查找。调用者的 `pc` 可能已经指向下一条指令，所以 [栈帧](../src/common/stack_frame.rs) 单独保留了 `instruction_pc`，用它判断调用指令是否位于 `try` 范围内。

### 捕获栈溢出后继续递归

栈已经满了，为什么还能在 `catch` 里调用另一个递归方法？[ExceptionFlowTest](../jre/src/tomato/test/ExceptionFlowTest.java) 先让 `recurse()` 无限调用自己，捕获异常后再用递归算出 1 到 10 的和。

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

每次调用 Java 方法时，[`push_stack_frame`](../src/common/stack_frame.rs) 都会在创建新栈帧前检查当前栈深度。栈里已有 1024 帧时，下一次调用就会抛出 `StackOverflowError`。`main` 和测试方法也占用栈帧，因此实际能递归的次数取决于调用前的栈深度。

这里的 `catch` 写在 `testStackOverflowRecovery()` 里。[异常分发器](../src/exception.rs) 找到它之前，已经逐层弹出了所有 `recurse()` 的栈帧，给 `sum(10)` 腾出了空间。如果递归方法带有 `synchronized`，每弹出一帧也会释放一层重入锁。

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

在 [vm.rs](../src/runtime/vm.rs) 里，`Arc` 让多个线程持有同一个 `Vm`，`Mutex` 保证每次只有一个线程能操作它。Java 的 `synchronized` 由[对象监视器](../src/runtime/threads.rs)实现。线程可以在持有 Java 对象锁时交出运行时锁，例如在同步方法中调用 `Thread.sleep()`。

以 `obj.value = 42` 为例，`putfield` 需要分别确定写入哪个对象，以及写入对象内的哪一个字段。

```text
操作数栈中的对象 ID  →  address_map[id]  →  对象在堆中的起始位置
常量池中的 Fieldref  →  类名、字段名、描述符  →  字段偏移量

字段位置 = 对象起始位置 + 6 字节对象头 + 字段偏移量
```

- [堆](../src/runtime/heap.rs) 用 `Vec<u8>` 存放对象和数组。普通对象的头部包含 2 字节标记区和 4 字节类 ID，分配大小按 8 字节对齐。引用值 0 表示 `null`。
- [类加载器](../src/classloader/class_loader.rs) 从父类的 `instance_size` 开始为子类分配字段偏移，保留父类私有字段的空间。静态字段的值保存在类元数据中。
- [元空间](../src/runtime/metaspace.rs) 从 `Fieldref` 指定的类开始，沿继承链匹配字段名和描述符。可以用 [FieldHidingTest](../jre/src/tomato/test/FieldHidingTest.java) 和 [FieldDescriptorTest](../jre/src/tomato/test/FieldDescriptorTest.java) 分别观察同名字段和同名异型字段的行为。

继续读源码时，可以按感兴趣的问题选择入口。

| 想看什么 | 从哪里开始 |
| --- | --- |
| 如何找到并执行 `main(String[])` | [main.rs](../src/main.rs) |
| 常量池、方法、字段和异常表如何表示 | [class.rs](../src/classfile/class.rs) |
| 方法调用怎样传参、创建栈帧、返回结果 | [opcode_invoke.rs](../src/interpreter/instructions/opcode_invoke.rs) · [opcode_return.rs](../src/interpreter/instructions/opcode_return.rs) |
| 实例字段和静态字段如何读写 | [opcode_field.rs](../src/interpreter/instructions/opcode_field.rs) · [opcode_static.rs](../src/interpreter/instructions/opcode_static.rs) |
| Native 方法怎样映射到 Rust 函数 | [native.rs](../src/native/native.rs) 按类名、方法名和方法描述符分发 |

### 每次调用方法都要用方法名查表吗？

以 `invokestatic #7` 为例，`#7` 指向调用方的常量池。首次解析普通方法引用时，[解释器](../src/interpreter/instructions/opcode_invoke.rs) 用类名、方法名和描述符查找声明方法，把类下标和方法下标存入调用方的 `resolved_methods[7]`。下次可以直接读取 `classes[class_id].method_info[method_id]`。[缓存测试](../tests/method_cache.rs) 在第一次调用后清空字符串查找表，验证第二次调用仍能找到方法。

`invokevirtual` 和 `invokeinterface` 还要根据实际对象选择实现。例如同一行 `list.add(x)` 先后传入两个 `ArrayList`，第二次可直接复用第一次选中的方法。换成 `LinkedList` 就要重新查找。每个调用类的每个方法引用最多缓存一种接收者类型，缓存中只存下标，不持有 Java 对象。参数检查照常执行，`null`、数组和 `super` 调用不走这个缓存。

例如 `(JD[I)V` 表示接收 `long`、`double`、`int[]` 三个参数，共占五个局部变量槽。首次调用时，解释器把参数在描述符中的位置和总槽数记到 `parameter_layouts`。下次直接用这些位置检查传入的引用类型。

同一个方法递归调用 100 次会创建 100 个[栈帧](../src/common/stack_frame.rs)。每个栈帧都有自己的 `pc`、局部变量和操作数栈。它们用 `Arc<MethodBody>` 共享字节码、类名、方法名和描述符，入栈时只复制引用。

方法正常返回后，线程可以留下清空的局部变量表和操作数栈供下次调用使用。每个线程最多保留 32 组，两块数组的容量合计超过 256 个槽就直接释放。下次调用会把局部变量重新标记为未初始化。

循环反复执行同一条 [`ldc`](../src/interpreter/instructions/opcode_ldc.rs) 时，当前栈帧记住最近一次加载数字常量的指令位置和数值。再次命中这个位置可以直接压栈，省去获取运行时锁的开销。字符串和类对象仍通过运行时读取。

### 重复执行 new 和字段指令会缓存什么？

以 `new User()` 为例，[new 指令](../src/interpreter/instructions/opcode_new.rs) 第一次执行时解析类并检查访问权限，把类下标记在调用类的常量池下标对应的位置。后续每次仍会检查初始化状态、分配独立的对象。

对 `a.age` 和 `b.age`，如果两条指令引用同一个常量池项，[实例字段指令](../src/interpreter/instructions/opcode_field.rs) 只需查一次字段偏移量。每次读写仍然使用各自的对象 ID，检查接收者类型、访问权限和 `final` 写入限制。

假如 `Child.count` 继承自 `Parent`，[静态字段指令](../src/interpreter/instructions/opcode_static.rs) 会缓存 `Parent` 的类下标和字段名。`getstatic` 每次都读取当前值，`putstatic` 每次都检查 `final` 写入权限。类初始化失败后，再次命中缓存也会抛出 `NoClassDefFoundError`。

[类型检查](../src/interpreter/instructions/opcode_instanceof.rs) 直接读取已有类名或数组头里的维数和元素类型。例如 `int[][]` 的每个元素都是 `int[]` 对象，所以可以转成 `Object[]`，但不能转成 `Object[][]`。

### 加载一个类时会执行静态代码吗？

[类加载器](../src/classloader/class_loader.rs) 的 `find_class` 只加载并缓存类信息。`init_class` 在首次主动使用时执行 `<clinit>`。例如 `Child.value` 继承自 `Parent`，读取它只初始化 `Parent`。之后执行 `new Child()` 才初始化 `Child`。

[ClassInitializationTest](../jre/src/tomato/test/ClassInitializationTest.java) 验证静态字段读写、静态方法调用、`Class.forName` 的初始化参数、父类和默认接口方法的初始化顺序，以及静态代码抛出异常后再次访问该类的行为。Tomato 目前使用同一份类缓存，没有实现自定义类加载器隔离。

## 跟踪一次 Lambda 调用

[InvokeDynamicTest](../jre/src/tomato/test/InvokeDynamicTest.java) 里有个加法器。同一行 Lambda 表达式可以创建两个加法器，分别记住不同的 `n`。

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
2. 第一次执行时，[解释器](../src/interpreter/instructions/opcode_invokedynamic.rs) 根据常量池和 `BootstrapMethods` 找到引导方法。[Lambda 链接代码](../src/classloader/lambda.rs) 生成一个实现 `IntUnaryOperator` 的类，解释器用类下标、方法下标和指令位置 `pc` 标识调用点。再次执行同一条指令会复用链接结果，两个重载方法即使在相同的 `pc` 创建 Lambda，也各自链接。
3. 每次执行 `adder` 都把当前的 `n` 写入新对象的 `arg$0` 字段。调用 `applyAsInt` 时，生成的转发方法读出 `arg$0`，再把它和 `x` 一起传给 `javac` 生成的 `lambda$...` 方法。捕获对象引用时，GC 像扫描普通实例字段一样追踪它们。

目前支持 Java 8 `LambdaMetafactory.metafactory` 和 `altMetafactory`，覆盖方法引用、装箱拆箱、基本类型拓宽、标记接口和桥接方法。暂不支持任意自定义引导方法、可变调用点和 Lambda 序列化。遇到不支持的引导方法会抛出 `BootstrapMethodError`。

## 运行多线程示例

直接调用 `run()` 会在当前线程执行。调用 `Thread.start()` 时，JDK 通过 [Native 方法 start0](../src/native/native_thread.rs) 创建入口栈帧。[Threads::start](../src/runtime/threads.rs) 启动操作系统线程，由新线程执行目标对象的 `run()`。若有未捕获异常，Tomato 调用 JDK 的 `dispatchUncaughtException()`。退出前调用 `Thread.exit()` 清理线程组和线程局部变量。主线程退出后，进程等待其他非守护线程结束。

```sh
cargo run --locked -- tomato/test/OddEvenPrinter
cargo run --locked -- tomato/test/ThreadCounterDemo
cargo run --locked -- tomato/test/ThreadParkTest
python3 -B tests/thread_demos.py
```

[OddEvenPrinter](../jre/src/tomato/test/OddEvenPrinter.java) 用两个 Runnable 交替打印 1 到 100。[差分脚本](../tests/thread_demos.py) 分别运行 7 个 demo，比较 OpenJDK 和 Tomato 的输出。每个进程默认限时 10 秒，可通过 `--timeout` 调整。

[线程表和监视器](../src/runtime/threads.rs) 按 Java 对象 ID 维护状态。同步方法退出时释放锁，异常导致栈帧弹出时也一样。线程争用某把对象锁时会标记这把锁。释放无人争用的锁时，解释器跳过共享条件变量的广播。下面几种调用在普通 Java 方法中对锁的影响不同。

| 调用 | 对锁和线程的影响 |
| --- | --- |
| `Thread.sleep(ms)` | 释放运行时锁，保留已持有的 Java 对象锁 |
| `obj.wait()` | 释放运行时锁和 `obj` 的全部重入层数，返回或抛出中断异常前先恢复持锁状态 |
| `obj.notify()` / `notifyAll()` | 唤醒一个或全部等待者，调用者继续持有对象锁，等待者需要重新竞争 |
| `LockSupport.park()` | 有许可时消耗许可并返回，否则等待唤醒或中断。等待期间保留 Java 对象锁，返回时保留中断标志 |
| `LockSupport.unpark(thread)` | 给目标线程一张许可，可以先于 `park()` 调用，多次发放最多保留一张 |
| `thread.join()` | Java 层循环检查 `isAlive()` 并调用 `wait()`，目标线程结束时唤醒等待者 |

[ThreadParkTest](../jre/src/tomato/test/ThreadParkTest.java) 验证许可、中断、相对与绝对超时、`ReentrantLock` 竞争和定时线程池。普通方法执行 `park` 时会释放运行时锁。嵌套类初始化仍持有运行时锁，如果 `park` 需要阻塞，解释器会抛出 `UnsupportedOperationException`。

`synchronized native` 实例方法锁住接收者，静态方法锁住声明类的 `Class` 对象。等待监视器时线程会先交出运行时锁。正常返回或抛异常时，Tomato 释放本次调用取得的那一层锁。[SynchronizedNativeTest](../jre/src/tomato/test/SynchronizedNativeTest.java) 通过两个线程竞争同一把锁，检查实例锁、类锁和重入时的异常释放。

## 在本机验证 HTTP

[LoopbackHttpTest](../jre/src/tomato/test/LoopbackHttpTest.java) 用系统分配的临时端口，在同一个解释器里完成 TCP 连接、请求、响应和关闭。[ThreadSocketTest](../jre/src/tomato/test/ThreadSocketTest.java) 在两个 Java 线程间收发数据。[SocketLifecycleTest](../jre/src/tomato/test/SocketLifecycleTest.java) 检查读超时后的连接复用，以及关闭输出后仍可接收响应。[NioSocketTest](../jre/src/tomato/test/NioSocketTest.java) 验证非阻塞接收、选择器唤醒、读写事件切换、直接缓冲区、半关闭和注销。四项都需要允许本地回环连接，NIO 用例还需要 Linux 版 Java 8 类库和 Unix 宿主。

```sh
cargo run --locked -- tomato/test/LoopbackHttpTest
cargo run --locked -- tomato/test/NioSocketTest
cargo run --locked -- tomato/test/ThreadSocketTest
cargo run --locked -- tomato/test/SocketLifecycleTest
```

[MyHttpServer2](../jre/src/tomato/test/MyHttpServer2.java) 在一个线程里依次处理请求，返回中文页面并按 UTF-8 字节数设置 `Content-Length`。用下面的命令启动，在另一个终端执行 `curl -i http://127.0.0.1:8080/` 验证，按 Ctrl+C 停止服务。

```sh
cargo run --locked -- tomato/test/MyHttpServer2
```

### 本机 HTTPS 测试

[测试脚本](../tests/https/run.py) 使用 Python 3、OpenSSL 和 JDK 工具生成临时证书，启动只监听 `127.0.0.1` 的 HTTPS 服务。先按上文配置完整的 Java 8 运行库。TLS 握手的计算量较大，推荐使用发布版。

```sh
cargo build --release --locked
install -m 755 target/release/tomato bin/tomato
python3 tests/https/run.py
```

OpenJDK 17 和 Tomato 各运行两次同一份 [Java 客户端](../tests/https/HttpsProbe.java)。指定含测试证书的临时信任库时，两边都协商了 TLS 1.3，收到了 HTTP 200 和正文 `A`。使用各自默认信任库时，两边都拒绝了这张自签名证书。脚本不修改系统信任库。此项独立于 25 个框架用例。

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

1. **触发**。[分配器](../src/runtime/heap.rs)只在分配时检查容量。对象恰好填满堆时，先写好对象头再触发回收。下一次分配将越界时，先回收再重试。Java 代码也可以用 `System.gc()` 主动请求一次回收。第一次请求会创建 `tomato-full-gc` 线程，后续请求复用该线程。
2. **读取当前栈和静态字段**。发起请求的线程持有 `Vm` 锁，[直接扫描](../src/memory/gc.rs)自己的局部变量表、操作数栈和已加载 Class 的静态引用字段。它把这些对象 ID 和堆交给 GC 线程。平时执行 `getfield`、`new` 等指令时无需遍历栈，写静态字段时也只更新 Class 本身。
3. **暂停其他线程**。等待运行时锁、监视器或阻塞 I/O 的线程会暂时交出原栈。纯计算线程每隔 256 条字节码在[安全点](../src/interpreter/instructions/op_code.rs)检查一次暂停请求。GC 线程拿到写锁后，直接扫描这些栈和因执行 `<clinit>` 暂停的外层栈。交出栈只移动 Rust 的 `Vec`，无需复制栈帧。
4. **广度优先标记**。[收集器](../src/memory/gc.rs)把 GC Roots 中的引用加入队列，出队时沿实例引用字段和数组中的引用查找下一层对象。每个对象首次入队时就标记，因此循环引用不会导致重复遍历。
5. **压缩与恢复**。收集器按地址顺序把存活对象移到堆前部，更新 `address_map`，保留对象 ID，清零腾出的空间，然后交还堆并恢复执行。回收后仍放不下的分配会抛出 `OutOfMemoryError`。单个对象超过整个堆容量时直接抛出同一类型的异常。虚拟机启动时会预留一个异常实例，以便堆耗尽时仍能抛出异常。

### 哪些引用能让对象存活

GC Roots 包括各线程栈里的引用、静态引用字段、存活的线程对象、监视器、类镜像、字符串字面量，以及 Native 调用和多步分配暂时持有的对象。动态调用 `String.intern()` 登记的字符串如果失去其他强引用，可以被回收。

[FullGcThreadTest](../jre/src/tomato/test/FullGcThreadTest.java) 的第一个用例把一个数组只留在等待线程的局部变量里。主线程反复分配对象触发 GC，再唤醒等待线程。等待线程要读回原值，还要确认自己重新持有对象锁。第二个用例让两个线程同时分配数组，分别校验计算结果。因此单独运行这个类会看到两行 `tomato/test/FullGcThreadTest passed`。

[FullGcTest](../jre/src/tomato/test/FullGcTest.java) 还会在准备第二个方法参数、嵌套静态初始化和递归调用的最深处主动触发 GC，验证调用者栈上仍在使用的对象。

```sh
# 验证继承字段、循环引用、多维数组和压缩后的对象身份
cargo run --locked -- -Xmx256k tomato/test/FullGcTest

# 用存活对象填满小堆，捕获 OutOfMemoryError 后再次分配
cargo run --locked -- -Xmx256k tomato/test/FullGcRecoveryTest
```
