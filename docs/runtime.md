# Tomato JVM 运行机制

[Tomato](../README.md) · 简体中文 | [English](runtime.en.md)

[异常](#跟踪一次异常跳转) · [堆与类加载](#运行时怎么组织) · [Lambda](#跟踪一次-lambda-调用) · [线程](#运行多线程示例) · [JMM](#java-内存模型与对象终结) · [HTTP](#在本机验证-http) · [Full GC](#full-gc) · [并发 GC](#并发-gc)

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

每个 [JavaThread](../src/runtime/vm.rs) 都有自己的栈和一份 `Vm`，其中保存临时引用、分配位置和解析缓存。各线程通过 `Arc<Runtime>` 访问同一个运行时。

```text
JavaThread A → 栈 A、Vm A ─┐
                           ├─ Runtime → 堆、类定义、监视器、GC
JavaThread B → 栈 B、Vm B ─┘
```

两个线程可以同时读写不同对象。静态字段各有一把锁。每个[类](../src/runtime/classes.rs)单独记录初始化状态和正在执行初始化的线程。该线程递归访问本类可以继续执行，其他需要初始化该类的线程会等待结果。Java 的 `synchronized` 由[对象监视器](../src/runtime/threads.rs)实现。

### 对象和字段放在哪里？

我第一次用 C 写 JVM 时，没处理好指针和内存管理，最后写崩了。换成 Rust 后，我先用 `HashMap` 模拟堆。后来嫌它慢，就自己管理对象地址和字段偏移。

以 `obj.value = 42` 为例，`putfield` 需要分别确定写入哪个对象，以及写入对象内的哪一个字段。

```text
操作数栈中的非空引用 ref  →  (ref - 1) × 8  →  对象在堆中的字节偏移
常量池中的 Fieldref  →  类名、字段名、描述符  →  字段偏移量

字段位置 = 对象起始位置 + 4 字节对象头 + 字段偏移量
```

[堆](../src/runtime/heap.rs)按 8 字节对齐。普通对象头占 4 字节，高 28 位是类编号，低 4 位为 0。数组头占 8 字节，第二个字保存长度。低 4 位沿用基本类型编号 4 到 11，12 表示一维引用数组，13 表示元素类未解析，14 表示多维数组。一维引用数组在高 28 位保存元素类编号，多维数组在这里保存共享布局的下标。同一种布局只登记一次元素类、基本类型和维度。

以 `User { int age; int score; long balance; String name; }` 为例，类加载器把 `balance` 放到对齐的位置，字段的声明顺序和反射编号保持不变。[对应测试](../src/runtime/heap/access_tests.rs)还检查克隆和两种 GC 后的字段值。

| 对象内字节 | 0–3 | 4–7 | 8–15 | 16–19 | 20–23 |
| --- | --- | --- | --- | --- | --- |
| 内容 | 对象头 | age | balance | score | name 引用 |

这个实例占 24 字节，字符串本身另计。只有一个 `long` 的对象仍会在头部后留 4 字节对齐空隙。

- 引用 0 表示 `null`。堆内偏移 0 编成 1，偏移 1000 编成 126。读取这个 `User` 的 `age` 时，先算出 `(126 - 1) × 8 = 1000`，再从 1004 读 4 字节。操作数栈中的引用、实例中的引用字段和引用数组元素均使用 32 位编码。
- [对象起始位图](../src/runtime/heap/regions.rs)每 8 字节堆空间只用 1 位记录是否有已发布的对象头。每 1 MiB 分区登记是否可能有对象头，GC 可跳过未用分区和大数组内部。另有[宽度位图](../src/memory/bitmap.rs)、分段位图和 GC 辅助数据，均在 `-Xmx` 之外。
- 身份哈希在首次使用时登记，Full GC 会更新其索引。对象移动后，`System.identityHashCode` 和默认 `Object.hashCode` 的结果保持不变。类自定义的 `hashCode` 仍由 Java 方法决定。
- 每个线程用自己的分配区（TLAB）分配小对象，最大 16 KiB。补充分配区时才锁住共享分配池。分配区预留的空间也算已使用。Full GC 压缩后旧分配区失效，并发 GC 保留工作线程仍在使用的分配区。
- 解释器和反射通过[数组视图](../src/runtime/heap.rs)在单次操作中复用数组位置、类型和长度。文件、套接字和压缩模块通过[字节缓冲区接口](../src/runtime/heap/bytes.rs)成批读写连续的 `byte[]`，跨段数组逐元素访问。阻塞期间只保留独立缓冲区和固定引用，返回后重新查找数组。
- 解释器和 JIT 都按对齐后的宽度进行原子读写。`int` 和引用占 32 位，`long` 和 `double` 占 64 位。更新较窄的值时用 CAS 保留相邻字段。Java 里的 `i++` 仍分成读、加、写三步，多线程共享计数器需要自己同步。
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

以 `invokestatic #7` 为例，`#7` 指向调用方的常量池。首次解析普通方法引用时，[解释器](../src/interpreter/instructions/opcode_invoke.rs) 先通过调用方的加载器得到类编号，再用类编号、方法名和描述符查找声明方法，把类下标和方法下标存入调用方的 `resolved_methods[7]`。下次可以直接读取 `classes[class_id].method_info[method_id]`。[缓存测试](../tests/method_cache.rs) 在第一次调用后清空字符串查找表，验证第二次调用仍能找到方法。

`invokevirtual` 和 `invokeinterface` 还要根据实际对象选择实现。例如同一行 `list.add(x)` 先后传入两个 `ArrayList`，第二次可直接复用第一次选中的方法。换成 `LinkedList` 就要重新查找。每个调用类的每个方法引用最多缓存一种接收者类型，缓存中只存下标，不持有 Java 对象。参数检查照常执行，`null`、数组和 `super` 调用不走这个缓存。

例如 `(JD[I)V` 表示接收 `long`、`double`、`int[]` 三个参数，共占五个局部变量槽。首次调用时，解释器把参数在描述符中的位置和总槽数记到 `parameter_layouts`。下次直接用这些位置检查传入的引用类型。

同一个方法递归调用 100 次会创建 100 个[栈帧](../src/common/stack_frame.rs)。每个栈帧都有自己的 `pc`、局部变量和操作数栈。它们用 `Arc<MethodBody>` 共享字节码、类名、方法名和描述符，入栈时只复制引用。

方法正常返回后，线程可以留下清空的局部变量表和操作数栈供下次调用使用。每个线程最多保留 32 组，两块数组的容量合计超过 256 个槽就直接释放。下次调用会把局部变量重新标记为未初始化。

循环反复执行同一条 [`ldc`](../src/interpreter/instructions/opcode_ldc.rs) 时，当前栈帧记住最近一次加载数字常量的指令位置和数值。再次命中这个位置可以直接压栈。字符串和类对象仍通过运行时读取。

### 重复执行 new 和字段指令会缓存什么？

以 `User user = new User();` 为例，解释器第一次执行 [`new`](../src/interpreter/instructions/opcode_new.rs) 时会解析类、检查访问权限，并按调用方的常量池下标缓存解析出的类编号。即使命中缓存，解释器仍会检查[类的初始化状态](../src/classloader/class_loader.rs)，在[堆](../src/runtime/heap.rs)上分配一个新对象，再把它的 32 位压缩引用压入操作数栈。

此时构造器还没执行。接下来的 [`dup`](../src/interpreter/instructions/opcode_dup.rs) 复制栈顶引用，[`invokespecial`](../src/interpreter/instructions/opcode_invoke.rs) 用其中一份调用 `User()`。构造器正常返回后，`astore` 把另一份引用存入局部变量 `user`。

对 `a.age` 和 `b.age`，如果两条指令引用同一个常量池项，[实例字段指令](../src/interpreter/instructions/opcode_field.rs) 只需查一次字段偏移量。每次读写仍然使用各自的对象引用，检查接收者类型、访问权限和 `final` 写入限制。

假如 `Child.count` 继承自 `Parent`，[静态字段指令](../src/interpreter/instructions/opcode_static.rs) 会缓存 `Parent` 的类下标和字段名。`getstatic` 每次都读取当前值，`putstatic` 每次都检查 `final` 写入权限。类初始化失败后，再次命中缓存也会抛出 `NoClassDefFoundError`。

[类型检查](../src/interpreter/instructions/opcode_instanceof.rs) 检查类的定义加载器、继承关系或数组头里的维数和元素类型。例如 `int[][]` 的每个元素都是 `int[]` 对象，所以可以转成 `Object[]`，但不能转成 `Object[][]`。

### 什么时候检查字节码？

在类和方法写入共享表之前，[验证器](../src/classloader/verifier/mod.rs) 沿着每个方法的分支走一遍，只记录值的类型。比如 `fconst_1` 压入一个 float，下一条 `ireturn` 要求栈顶是 int。即使从来没人调用这个方法，验证也会失败，该类的静态代码块和 main 都不会执行。

[解码器](../src/classfile/bytecode.rs) 先标记每条指令的起点，防止跳到指令中间。两条分支走到同一处时，两边的栈和局部变量都要符合[栈映射表](../src/classloader/verifier/stack_map.rs)的要求。异常处理器入口的栈上只有一个异常对象。对于没有栈映射表的旧版类，Tomato 从各条路径推导入口类型。验证结束后，这些临时帧就会释放。

### 加载一个类时会执行静态代码吗？

[类加载器](../src/classloader/class_loader.rs) 的 `find_class` 只加载并缓存类信息。`init_class` 在首次主动使用时执行 `<clinit>`。例如 `Child.value` 继承自 `Parent`，读取它只初始化 `Parent`。之后执行 `new Child()` 才初始化 `Child`。

[ClassInitializationTest](../jre/src/tomato/test/ClassInitializationTest.java) 验证静态字段读写、静态方法调用、`Class.forName` 的初始化参数、父类和默认接口方法的初始化顺序，以及静态代码抛出异常后再次访问该类的行为。

### 为什么两个同名类不能互相强转？

假设应用和两个插件都包含 `probe.Plugin`。在 [LoaderProbe](../tests/classloader/LoaderProbe.java) 里，应用的静态字段 `counter` 初始为 1，两个插件的初始值都是 7。反射把插件 A 的值改成 41 后，三个对象调用 `value()` 的结果分别是 2、42、8。

1. [加载逻辑](../src/classloader/loader.rs) 先查发起加载的对象有没有请求过这个名字。未命中时，Tomato 回调它的 Java `loadClass(String)`。JDK 默认先问父加载器，插件也可以重写方法，优先查找自己的类。
2. 如果父加载器已经定义了该类，委派成功后子加载器记录同一个 `class_id`。如果两个子加载器分别调用 `defineClass`，它们各自得到一个编号，`getClassLoader()` 返回实际定义者。加载器执行 Java 代码时，类表的写锁已经释放。
3. [反射](../src/native/java/lang/reflect.rs)、字段、方法、类型判断和 JIT 都要保留这个区别。两个插件都能实现父加载器的 `Service`，但 A 的 `Plugin[]` 不能存入 B 的 `Plugin`。跨加载器方法签名要求同一个类型时，冲突会触发 `LinkageError`。

Full GC 保留类镜像、保护域和已登记的加载器。反复创建新的加载器会累积类元数据，当前没有类卸载。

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

直接调用 `run()` 会在当前线程执行。调用 `Thread.start()` 时，JDK 通过 [Native 方法 start0](../src/native/java/lang/thread.rs) 创建入口栈帧。[Threads::start](../src/runtime/threads.rs) 启动操作系统线程，由新线程执行目标对象的 `run()`。若有未捕获异常，Tomato 调用 JDK 的 `dispatchUncaughtException()`。退出前调用 `Thread.exit()` 清理线程组和线程局部变量。主线程退出后，进程等待其他非守护线程结束。

```sh
cargo run --locked -- tomato/test/OddEvenPrinter
cargo run --locked -- tomato/test/ThreadCounterDemo
cargo run --locked -- tomato/test/ThreadParkTest
python3 -B tests/thread_demos.py
```

[OddEvenPrinter](../jre/src/tomato/test/OddEvenPrinter.java) 用两个 Runnable 交替打印 1 到 100。[差分脚本](../tests/thread_demos.py) 分别运行 7 个 demo，比较 OpenJDK 和 Tomato 的输出。每个进程默认限时 10 秒，可通过 `--timeout` 调整。

[线程表和监视器](../src/runtime/threads.rs) 按固定的 Java 对象引用 维护状态。同步方法退出时释放锁，异常导致栈帧弹出时也一样。线程争用某把对象锁时会标记这把锁。释放无人争用的锁时，解释器跳过共享条件变量的广播。下面几种调用在普通 Java 方法中对锁的影响不同。

| 调用 | 对锁和线程的影响 |
| --- | --- |
| `Thread.sleep(ms)` | 向 GC 登记引用，保留已持有的 Java 对象锁 |
| `obj.wait()` | 释放 `obj` 的全部重入层数，返回或抛出中断异常前先恢复持锁状态 |
| `obj.notify()` / `notifyAll()` | 唤醒一个或全部等待者，调用者继续持有对象锁，等待者需要重新竞争 |
| `LockSupport.park()` | 有许可时消耗许可并返回，否则等待唤醒或中断。等待期间保留 Java 对象锁，返回时保留中断标志 |
| `LockSupport.unpark(thread)` | 给目标线程一张许可，可以先于 `park()` 调用，多次发放最多保留一张 |
| `thread.join()` | Java 层循环检查 `isAlive()` 并调用 `wait()`，目标线程结束时唤醒等待者 |

[ThreadParkTest](../jre/src/tomato/test/ThreadParkTest.java) 验证许可、中断、相对与绝对超时、`ReentrantLock` 竞争和定时线程池。阻塞的 `park` 会向 GC 登记引用，在类初始化中还会包含外层调用栈里的对象。

`synchronized native` 实例方法锁住接收者，静态方法锁住声明类的 `Class` 对象。等待监视器前，线程先向 GC 登记引用。正常返回或抛异常时，Tomato 释放本次调用取得的那一层锁。[SynchronizedNativeTest](../jre/src/tomato/test/SynchronizedNativeTest.java) 通过两个线程竞争同一把锁，检查实例锁、类锁和重入时的异常释放。

`Thread.getStackTrace()` 和 `Thread.getAllStackTraces()` 复用 GC 安全点。线程阻塞时会记录各 Java 栈帧的类、方法和字节码位置。请求调用栈时，虚拟机暂停线程并复制这些记录，等线程恢复后再创建 `StackTraceElement` 数组。采集调用栈本身不会触发回收。

## Java 内存模型与对象终结

[MemoryModelProbe](../tests/concurrency/MemoryModelProbe.java) 用两个线程收发消息。发送方先写普通字段 `payload`，再写 `volatile` 字段 `sequence`。接收方读到本轮序号时，就能看到发送方在发布序号前写入的数据。读完后，接收方写回 `ack`，发送方等到确认才会覆盖这条消息。

[SynchronizationProbe](../tests/concurrency/SynchronizationProbe.java) 检查了一个容易写错的时序。线程在 `wait()` 中被中断，另一线程仍持有对象锁。等待线程在重新拿到锁之前应保留中断标志，拿回锁并恢复原来的重入次数后，才清除标志并抛出 `InterruptedException`。

对象终结也涉及跨线程可见性。两种 GC 都通过 JDK 8 的引用队列把对象交给 `Finalizer` 线程，保证它能看到构造器写入的内容。[FinalizationProbe](../tests/concurrency/FinalizationProbe.java) 暂时阻塞终结线程，让两个互相引用的对象排队，连续触发三次 GC，再检查对象是否完整。另一个对象在 `finalize()` 中把自己保存到静态字段，复活后再次失去引用也只会被自动终结一次。JVM 退出前不保证执行完所有回调。

在项目根目录复测并发、两种 GC、Unsafe 和 JIT 相关路径。

```sh
./test.sh --only concurrency concurrent-gc unsafe jit
```

常规回归覆盖 6 个程序、3 种执行模式（解释器、普通 JIT、分层 JIT）和 2 种 GC，共 36 次运行。另一次 macOS arm64 本机复测使用 4 MiB 堆，覆盖 26 个场景，含同步和异步分层编译，累计 **960 次运行**的断言结果与 OpenJDK 一致。[验证范围](runtime-hardening.md#验证范围)列出了各程序的检查项。这些测试无法穷尽线程交错和 JMM 的全部因果性条件。

## 在本机验证 HTTP

[LoopbackHttpTest](../jre/src/tomato/test/LoopbackHttpTest.java) 用系统分配的临时端口，在同一个解释器里完成 TCP 连接、请求、响应和关闭。[ThreadSocketTest](../jre/src/tomato/test/ThreadSocketTest.java) 在两个 Java 线程间收发数据。[SocketLifecycleTest](../jre/src/tomato/test/SocketLifecycleTest.java) 检查读超时后的连接复用，以及关闭输出后仍可接收响应。[NioSocketTest](../jre/src/tomato/test/NioSocketTest.java) 验证非阻塞接收、选择器唤醒、读写事件切换、直接缓冲区、半关闭和注销。[NioClientTest](../jre/src/tomato/test/NioClientTest.java) 验证阻塞与非阻塞连接、连接被拒、读超时、多缓冲区读写、跨线程关闭和中断。[NioDatagramTest](../jre/src/tomato/test/NioDatagramTest.java) 验证 UDP 单播、发送地址、报文截断、非阻塞接收、选择器事件和断开连接。六项都需要允许本地回环连接，NIO 用例还需要 Linux 版 Java 8 类库和 Unix 宿主。

连接被拒绝时，套接字也可能报告可写。[通道实现](../src/native/sun/nio/channel.rs)收到连接事件后会检查套接字错误，确认连接是否成功。线程阻塞等待连接或接收新连接时，会同时监听一个唤醒端点。其他线程关闭通道时，关闭唤醒端点的另一端即可让等待线程返回，由 Java 区分异步关闭和线程中断。

```sh
cargo run --locked -- tomato/test/LoopbackHttpTest
cargo run --locked -- tomato/test/NioSocketTest
cargo run --locked -- tomato/test/NioClientTest
cargo run --locked -- tomato/test/NioDatagramTest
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

默认模式 `-Xgc:full` 使用独立线程执行 **Stop the World（STW）全堆标记与压缩**。默认 Java 堆上限为 4 MiB。`-Xmx` 接受字节数或带 `k`、`m`、`g` 的整数，后缀不区分大小写。64 位宿主上可指定 `-Xmx32g`。引用 0 留给空值，最大可用容量为 32 GiB 减 8 字节。这个限制只适用于 Java 堆，Rust 侧的元空间、线程栈和 GC 辅助数据另占内存。

```sh
cargo run --locked -- -Xmx256k -verbose:gc tomato/test/FullGcThreadTest
```

原版 JDK 的启动过程需要分配线程组、系统属性和类加载器等对象。实测 Corretto 8 在 64 KiB 和 128 KiB 堆上会在进入 `main` 前耗尽内存。这里用 256 KiB 演示回收。下面是一次运行中标准错误流里的第一条 GC 日志，具体数值会随运行环境和线程调度变化。

```text
[Full GC #1] 257056 -> 148296 bytes, Xmx=262144, live=2505, thread=tomato-full-gc
```

这次回收前堆里还剩 5,088 字节，下一次分配已经放不下了。GC 回收了 108,760 字节，保留了 2,505 个对象。日志中的 `thread` 是实际执行回收的线程名。

### 一次回收如何完成

1. **触发**。[分配器](../src/runtime/heap.rs)只在分配时检查容量。对象恰好填满堆时，先写好对象头再触发回收。下一次分配将越界时，先回收再重试。Java 代码也可以用 `System.gc()` 主动请求一次回收。第一次请求会创建 `tomato-full-gc` 线程，后续请求复用该线程。
2. **登记引用**。发起请求的线程[扫描](../src/memory/gc.rs)自己的局部变量表、操作数栈、临时引用和因执行 `<clinit>` 挂起的外层调用栈。其他线程在等待监视器、等待类初始化、睡眠或阻塞网络 I/O 前也会登记这些引用。
3. **等待安全点**。解释器每隔 256 条字节码在[安全点](../src/interpreter/instructions/op_code.rs)检查暂停请求。[JIT 循环](jit.md#循环遇到-gc-怎么办)定期检查请求，收到请求后按槽位映射提交引用，或先恢复多层 Java 栈帧。运行中的工作线程全部暂停后，GC 线程汇总各线程登记的引用、静态字段和其他根。
4. **广度优先标记**。[收集器](../src/memory/gc.rs)把 GC Roots 中的引用加入队列，出队时沿实例引用字段和数组中的引用查找下一层对象。每个对象首次入队时就标记，因此循环引用不会导致重复遍历。
5. **处理特殊引用**。显式 GC 保留软引用的目标，堆满或分配失败时按弱引用处理。先清除符合条件的弱引用，再保留所有等待终结的对象并遍历其引用图，最后处理虚引用。通过 `discovered` 将需要通知的引用连成链表，交给 Java 8 的 `Reference.pending`。两种收集器共用这段[引用处理代码](../src/memory/gc.rs)。JDK 的 `Finalizer` 线程执行回调后清空终结引用。若回调复活对象，新建立的强引用会使对象继续存活，系统不会再次为它登记终结方法。
6. **压缩与恢复**。[收集器](../src/runtime/heap/compact.rs)按 1 MiB 分区临时记录搬迁距离发生变化的位置，用起始位图和标记位图筛出存活对象，按地址顺序修正实例字段、数组元素并前移对象。只有能放入固定对象之间的最大空洞时才查空闲表。有对象搬迁时，静态字段、字符串池和可写栈快照也随之更新。所有存活对象都留在原位时，跳过引用修正和复制。两种情况都清零空闲区间并清除旧的宽度标记。线程恢复时把新引用写回 Java 栈和 JIT 引用槽，整数值不会被改写。回收后放不下的分配会抛出 `OutOfMemoryError`。

在 Native 或分配操作中途，Rust 代码可能还持有引用副本。这些临时根、阻塞线程借出的栈引用、类镜像、活线程、使用中的锁和关联宿主资源的对象会固定位置。压缩可以利用固定对象之间的空洞，但不能保证总空闲量等于最大连续空间。常规 `System.gc()` 和解释器、JIT 安全点可以改写当前 Java 栈。

[搬迁测试](../tests/jit/RelocationProbe.java)覆盖循环引用、哈希表、监视器和数组克隆。以下可选测试需要 64 位宿主和足够的虚拟地址空间，只触碰大数组中的少量页面。

```sh
cargo test --locked --lib high_address_relocation -- --ignored
python3 tests/jit.py --tomato target/release/tomato --large-heap
python3 tests/jit.py --tomato target/release/tomato --large-heap --concurrent-gc
```

恢复执行后，JDK 的 `ReferenceHandler` 线程负责把引用送入 `ReferenceQueue` 或调用 `Cleaner.clean()`。若处理线程正持有 `Reference.lock` 或上一批还未取完，[线程表](../src/runtime/threads.rs)会暂存新的链头并将它们作为 GC 根。直接缓冲区的释放由 JDK 的清理回调完成。直接内存限额与 Java 堆上限取相同数值，分别计量。直接通过 `Unsafe.allocateMemory` 分配的内存仍需调用方负责释放。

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

## 并发 GC

```sh
./bin/tomato -Xgc:concurrent -Xmx256k -verbose:gc tomato/test/FullGcThreadTest
./test.sh --only concurrent-gc bench-gc
```

[并发收集器](../src/memory/concurrent_gc.rs)和 Full GC 共用根扫描、广度优先遍历和引用队列处理。启动时选定模式。并发模式不会自动切回 Full GC，也不会搬动存活对象。

1. 补充分配区时检查堆用量。初始触发线为 70%。如果一轮结束时已用空间还在触发线上方，等再消耗四分之一剩余空间后才发起下一轮。空间不足时立即请求回收。
2. GC 先开启写屏障，等每个运行线程走过一次安全点，再请求各线程提交栈里的引用。每个线程提交后就继续运行。阻塞线程使用已经登记的引用。JIT 线程在循环安全点或退出机器码后响应。一个线程迟迟不响应会延后清扫。
3. 标记期间覆盖强引用前保护旧值和新值。解释器、JIT、静态字段、引用数组、批量复制和 Unsafe 写入都需要遵守这条规则。本轮新分配的对象直接保留。并发删除的部分引用指向的对象可能多活一轮。
4. GC 排空遍历队列和写屏障提交的引用，在同一把短时锁下封闭队列。弱引用读取和动态字符串池查询也参与这个步骤，封闭后不能再取到未标记的目标。处理引用队列和宿主资源后，清零死对象并分批交还空间。

### 分散的空闲空间

[分配器](../src/runtime/heap.rs)优先使用单个连续块。[空闲表](../src/memory/free_list.rs)按地址合并相邻块，按大小查找可用块。当空闲总量够、最大单块不够时，先按总字节数预留，再从多个块取得空间。比如两个 32 字节的空洞可以装下一个 48 字节对象，剩余 16 字节仍可分配。

连续对象仍按偏移访问。跨块对象在单独的位图中登记，并单独保存逻辑偏移到物理地址的映射。分段边界按 8 字节对齐，单次字段读写不会跨段。JIT 遇到不能按连续地址访问的对象时，会将相关指令交回解释器。空洞可复用，物理地址仍然分散，8 字节对齐、线程预留和段表都有成本。

`System.gc()` 会等待从请求后开始的一轮回收。缺少空间的分配线程可以等待预留块，仍无法分配时抛出 `OutOfMemoryError`。其他线程继续运行。线程转储仍使用原有的全局安全点。

[延迟测试](../tests/concurrency/GcLatency.java)在 32 MiB 堆中保留 12 万个数组，主线程连续调用 20 次 `System.gc()`，另一线程反复读取 `System.nanoTime()`。每种模式丢弃一轮预热，再按交替顺序取 5 轮中位数。最长采样间隔也包含操作系统调度、时钟调用和线程本身的开销，不能当作 GC 停顿上限。
