# Tomato 运行时改造提案

堆布局已压缩，字段访问仍沿用 32/64 位混合宽度。字段可见性、类初始化和 JIT 循环安全点已有专项回归。

## 1. 堆访问宽度与验证

**本轮建议保留现有的 32/64 位布局。** 两个线程各写一个相邻的 `int` 时，当前实现可以分别写入。把它们合成一个 64 位字后，写入者需要保留邻居的值，一旦整个字在此期间发生变化就要重试。下方的实验专门测量这笔开销。

### 哪些条件必须一直成立

Rust 要求未同步且有写入的原子访问避免部分重叠。两个不重叠的 32 位单元可以独立更新。若要把它们切换成一个 64 位单元，必须先确保旧访问和新访问之间存在同步关系。构造原子视图还需要正确对齐、有效的存储和受限的引用生命周期。[Rust 原子内存模型](https://doc.rust-lang.org/std/sync/atomic/index.html) · [AtomicU32::from_ptr](https://doc.rust-lang.org/std/sync/atomic/struct.AtomicU32.html#method.from_ptr)

`wide` 描述当前布局。它本身不提供线程同步。下面列出各条路径共同承担的条件。

| 阶段 | 必须满足的条件 | 重点检查 |
| --- | --- | --- |
| [字段布局](../src/classloader/class_loader.rs) | 实例继承父类的偏移和宽字段清单。字段自然对齐，每个 8 字节块放一个宽槽或两个窄槽 | `long`、`double` 使用 64 位。对象头、数组长度、引用、`int`、`float` 使用 32 位。更窄的字段更新时保留同一 32 位槽里的其他位 |
| [分配与发布](../src/runtime/heap.rs) | 初始化布局、引用数组的元素类编号和头部。并发标记期间先保护新对象，再用 Release 发布对象起始位，扫描端使用 Acquire 读取 | 普通对象的第一个字段可位于 +4，和对象头共用一个 8 字节块。不能用 64 位操作覆盖它们。所有数组从 +8 开始存放元素 |
| [解释器和 Unsafe](../src/native/sun/misc/unsafe.rs) | 普通堆访问按 `word32` 或 `word64` 的布局检查取值。Unsafe CAS 先核对类型、范围和对齐 | 非对齐的按字节访问须拆开。引用写入仍需 GC 屏障，变更宽度不能省掉它 |
| [链表扩容](../src/jit/compiler/intrinsics/hashmap.rs) | `jit_field_reader` 只接受没有宽槽的类，两个字段都须按 4 字节对齐且位于实例内 | 每个引用验证发布位、连续性和精确类。只在无安全点的扫描期间使用 `narrow_words`。修改引用时保留标记期屏障 |
| [数组复制与克隆](../src/runtime/heap.rs) | `array_words32` 只覆盖连续窄数组的有效载荷。重叠复制选择正确方向。克隆遵循来源布局 | [分段边界](../src/memory/free_list.rs)按 8 字节对齐。跨块时重新定位，不能把两段拼成连续原子视图 |
| [JIT](../src/jit/compiler/heap.rs) | 根据解析后的类型生成正确对齐、正确宽度的原子指令。检查偏移范围和起始位，跨块时回退 | 机器码直接访问堆，绕过 Rust 的宽度断言。不得把旧物理地址带过可能移动对象的安全点 |
| [回收与复用](../src/runtime/heap.rs) | Full GC 在所有工作线程暂停后整字搬移并复制布局标记。并发 GC 先撤销死对象的起始位，按原宽度清零，再在分配池锁保护下归还空间 | 撤销起始位前必须确保没有仍在使用该对象的读写者。清空起始位或修改 `wide` 无法撤销已发出的指针 |

这些条件依赖根扫描、屏障和安全点协议。一次压力测试通过只能说明该次运行没观察到违例。

### 一条命令做对照

```sh
./test.sh --only bench-heap
```

[脚本](../tests/benchmark/heap_access.py)先运行 release 版堆测试，通过后再单独运行[计时实验](../src/runtime/heap/atomic_bench.rs)。每轮数据和中位数在 `target/test-results/<本次目录>/bench-heap.log`。日常 Rust 测试会跑正确性检查，跳过计时。两套实验代码都只在测试构建中编译。

- [新增检查](../src/runtime/heap/access_tests.rs)覆盖跨线程读取已发布的数组、两种 GC 下同一地址在 `int[]`、`long[]`、`double[]` 间切换，以及 Unsafe CAS 的成功、失败、类型和对齐。原有[堆测试](../src/runtime/heap.rs)覆盖重叠复制、跨块克隆和压缩。
- A 按 `int[66]` 分配，使用现有 `Heap::write` 和 `Heap::compare_exchange`。B 在单独的 `long[33]` 中模拟每个字两个 32 位值，全程只以 64 位访问其载荷。两者都经过地址查询和宽度检查，使用 `SeqCst`。两个线程分别递增和递减自己负责的值，最后校验两边。另有用旧快照强制触发冲突的测试，检查邻居变化时重试、目标变化时返回失败。
- B 只比较 32 位数据更新的算法。计时不包含 JIT、Java 解释器分派、引用屏障或 GC。现有 [Java 并发测试](../tests/concurrency/ConcurrentProbe.java)覆盖真实相邻字段和数组，运行 `./test.sh --only concurrency concurrent-gc unsafe` 可复测当前实现。

### 本机结果

macOS arm64，Rust 1.96.0，release。共六个独立测试进程，每个进程每项预热一轮，交替 A/B 顺序测十轮。表内各指标取 60 轮中位数，吞吐比为两列中位数之比。当前脚本每次启动三个测试进程。每个线程每轮写 2,048 批，每批 256 次。吞吐单位为百万次写入/秒。P99 是每轮所有工作线程的单批耗时第 99 百分位，单位为微秒。重试只统计 B 中代码可见的整字 CAS 失败。

| 操作 | 写入位置 | A 吞吐 | B 吞吐 | A/B | A P99 | B P99 | B 每千次写入重试 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 普通写 | 单线程 | 232.36 | 115.31 | 2.01× | 1.21 | 2.33 | 0.00 |
| 普通写 | 双线程，间隔 4 字节 | 185.50 | 14.46 | 12.83× | 3.33 | 48.96 | 622.71 |
| 普通写 | 双线程，间隔 8 字节 | 179.49 | 24.45 | 7.34× | 3.44 | 24.94 | 0.00 |
| 普通写 | 双线程，间隔 256 字节 | 466.00 | 230.52 | 2.02× | 1.15 | 2.29 | 0.00 |
| CAS | 单线程 | 161.64 | 117.87 | 1.37× | 1.67 | 2.27 | 0.00 |
| CAS | 双线程，间隔 4 字节 | 27.81 | 14.75 | 1.89× | 30.17 | 49.08 | 658.42 |
| CAS | 双线程，间隔 8 字节 | 28.93 | 24.83 | 1.17× | 34.04 | 23.44 | 0.00 |
| CAS | 双线程，间隔 256 字节 | 323.15 | 232.98 | 1.39× | 1.67 | 2.29 | 0.00 |

相邻普通写的吞吐比在六个进程中为 10.12× 至 16.77×，波动较大。间隔 8 字节时，两个线程已经写入不同的 64 位字。B 没有整字重试，普通写吞吐仍低于 A。当前实验没有固定核心或采集缓存事件，无法进一步拆分调度和缓存一致性的影响。CAS 间隔 8 字节时 B 的批次 P99 更低，A 的总吞吐略高。

A 需要维护布局标记和两处窄原子视图。B 的普通写增加了读取旧字、掩码合并和重试循环。实验没有增加 `unsafe`，也没有移除现有视图。完整迁移要同步改动 JIT、复制、引用屏障和清扫，尚无法给出整机代码量和性能变化。建议先保留 A，优先核对 JIT 对布局的假设。若某条具体路径难以保证宽度约束，再试验只改该路径的方案 C。

## 2. 字段可见性和类初始化

### Java 代码可以依赖什么

线程 A 先写普通字段 `payload`，再把 `volatile` 字段 `ready` 改为 `true`。线程 B 读到这次写入的 `true` 后就能看到 A 在此之前写的 `payload`，前提是没有其他线程再修改数据。这条先行发生关系可以传递。把 `ready` 改成普通字段后，Java 程序不能依赖相同的结果，也不能靠 `sleep` 或 `yield` 获得可见性。[JLS 17.4.5](https://docs.oracle.com/javase/specs/jls/se8/html/jls-17.html#jls-17.4.5)

| 规则 | Tomato 的实现 |
|---|---|
| 默认初始化 | 堆先清零再发布地址，GC 复用空间也要先清零。数组槽和对象字段在 Java 赋值前为零或 `null`。 |
| 普通实例字段 | [解释器](../src/interpreter/instructions/opcode_field.rs)对独占 32 或 64 位的数值采用 Acquire 读、Release 写。[ARM64 JIT](../src/jit/compiler/heap.rs) 对普通实例字段和数组的对齐 32 位槽可使用单条 `LDR`，包括引用。它保证单槽读取不撕裂，跨线程发布仍需正确同步。对象起始位的 Acquire 检查、弱引用读屏障和引用写屏障保留。 |
| 基本类型数组复制 | 两个不同的连续基本类型数组之间复制时，若元素宽度不超过 4 字节，ARM64 的对齐区间每轮复制 4 个字。用 [LDP/STP 的 W 寄存器对](https://documentation-service.arm.com/static/68cd1a81cccf2a5517018d62#page=38) 保持每个对齐 32 位单元的原子性。循环前用 Release 屏障约束先前访问，循环后用 Acquire 屏障约束后续访问。各组之间没有屏障，其他线程可能看到不同组的新旧值。末尾不足 4 个字时逐字执行 Acquire 读和 Release 写。整次复制不保证原子性，跨线程发布仍需同步。 |
| `volatile` | 以解析到的声明为准，包含父类同名字段。实例访问使用顺序一致的原子操作。每个静态字段有一把锁，解释器、机器码和 Unsafe 通过同一把锁读写。类加载器拒绝同时标记为 `final` 和 `volatile` 的字段。 |
| 相邻字段与数组元素 | [堆](../src/runtime/heap.rs)用掩码和 CAS 更新共享一个字的窄值。单独读写 `long` 和 `double` 时保留整个 64 位值。复合操作如 `count++` 仍需锁或原子类。 |
| `synchronized` | [线程表](../src/runtime/threads.rs)在同一把短时锁内交接监视器。同步块、同步方法、同步 native 和 Unsafe 共用固定的对象引用。静态同步方法锁定声明类的 Class 对象。 |
| `wait` 与中断 | 在表锁内移出等待集，记录通知和中断的先后。先中断时，恢复全部重入层数后清标志并抛异常，后来的通知仍可交给其他线程。先通知时正常返回并保留后来的中断标志。超时后重新竞争监视器，等待期间保留对象根。[JLS 17.2](https://docs.oracle.com/javase/specs/jls/se8/html/jls-17.html#jls-17.2) |
| 启动、终止与中断检测 | 在创建宿主线程前注册 Java 线程。结束时持表锁移除记录并通知等待者。成功等待终止的 `join` 和检测到终止的 `isAlive` 都经过线程表。中断设置和检测也由表锁协调。 |
| 类初始化 | 每个类单独同步。初始化线程递归访问本类时可以读到默认值。其他线程等待成功或失败，成功状态以 Release 写入、Acquire 读取。 |

### 构造器和 final 字段

`final int[] data` 的引用赋值后，构造器可能继续写入 `data[0]`。冻结的时间点因此要覆盖构造器退出。只要对象没有提前逸出，即使通过普通引用看到它，也应看到完整的 `final` 值以及冻结前经该引用写入的内容。构造结束后继续修改数组仍需同步。[JLS 17.5](https://docs.oracle.com/javase/specs/jls/se8/html/jls-17.html#jls-17.5)

- [正常返回](../src/interpreter/instructions/opcode_return.rs)和[异常出栈](../src/exception.rs)执行同一个 Release 屏障。异常在本构造器内被捕获时，等到真正离开方法才冻结。
- [JIT](../src/jit/compiler.rs)在声明实例 `final` 字段的构造器返回处生成屏障，包含内联和机器码之间直接调用的情况。循环优化不能跨过屏障、调用或 `volatile` 访问复用旧值。[ARM64 后端](../src/jit/backend/arm64/asm.rs)用 `LDAR` 和 `STLR` 读写需要同步的槽，用 `LDAXR` 和 `STLXR` 实现 CAS，显式屏障生成 `DMB ISH`。
- [Unsafe](../src/native/sun/misc/unsafe.rs)按偏移找到实际声明的字段。反射和 Unsafe 在构造后成功改写实例 `final` 字段时再次冻结。引用读写保留 GC 屏障。`System.in`、`out`、`err` 从静态槽读取当前值，允许通过标准方法替换。

### 构造器和自动终结

[类加载器](../src/classloader/class_loader.rs)记录类自己声明或继承的终结方法。Java 8 运行库的 `Object.<init>()` 只有一条 `return`。[解释器](../src/interpreter/instructions/opcode_invoke.rs)在此处调用 `Finalizer.register(this)`。同一条构造器链只经过这里一次。若在调用父构造器之前就抛错，对象没有登记。若在成功调用之后抛错，对象仍具备被终结的条件。[JLS 12.6](https://docs.oracle.com/javase/specs/jls/se8/html/jls-12.html#jls-12.6)

JIT 在这里检查实际类型，需要登记时回到解释器。`Object.clone()` 不执行构造器，复制后单独登记副本。构造期间对象由活动栈保活。Full GC 的安全点和并发 GC 的根快照都通过线程同步取得根，GC 再通过监视器和 JDK 引用队列把终结任务交给 Java 线程。终结方法能读到构造器写入的普通字段和引用。

两个收集器共用[引用处理](../src/memory/gc.rs)。先清弱引用，再选出需要终结的对象，一起标记并遍历它们能访问的对象。此后才处理虚引用。等待入队和等待回调期间仍然保留终结目标。JDK 负责调用、忽略回调抛出的异常、清空引用。复活的对象不会重新登记。`System.runFinalization()` 可以协助处理已入队的任务。它不保证所有不可达对象都会在返回前完成终结。

### 验证范围

运行 `./test.sh --only concurrency concurrent-gc unsafe`。两个收集器各在解释器、普通 JIT、分层 JIT 下运行下列六个程序，用同一份 Java 8 字节码和 OpenJDK 对照。用例检查禁止出现的结果，允许不同的合法调度。

| 程序 | 检查 |
|---|---|
| [MemoryModelProbe](../tests/concurrency/MemoryModelProbe.java) | 发布普通字段和数组复制结果、交叉读写 volatile、继承隐藏字段、构造完成后的 final、同步方法和异常解锁 |
| [InitializationProbe](../tests/concurrency/InitializationProbe.java) | 初始化阻塞、父类失败、首次 Error 对象身份 |
| [SynchronizationProbe](../tests/concurrency/SynchronizationProbe.java) | 通知和中断的两种顺序、启动和终止、中断传递数据、两个读者观察静态与实例 volatile 的顺序 |
| [PublicationProbe](../tests/concurrency/PublicationProbe.java) | 异常退出构造器、反射修改 final、lazySet 和 CAS、替换标准流 |
| [RacyAccessProbe](../tests/concurrency/RacyAccessProbe.java) | 复用后初始值、互相转发不能凭空造值、相邻字节独立更新、并发数组复制时单个 int 不撕裂、volatile 宽字段不撕裂 |
| [FinalizationProbe](../tests/concurrency/FinalizationProbe.java) | 终结队列中的循环图、构造写入可见性、复活与虚引用、继承和克隆、失败构造器的登记时机 |

[UnsafeProbe](../tests/unsafe/UnsafeProbe.java)另测静态 CAS、写入顺序、内存屏障与普通 Java 字节码的配合。测试只能覆盖选定的线程交错。尚未穷举 [JLS 17.4.8 的因果性条件](https://docs.oracle.com/javase/specs/jls/se8/html/jls-17.html#jls-17.4.8)，也未在所有目标架构上验证。

## 3. JIT 循环安全点与恢复

[循环安全点](jit.md#循环遇到-gc-怎么办)复用现有退出记录。每个保存的 Java 帧都包含字节码位置、局部变量和操作数类型。单帧按类型筛选引用，内联和跨方法调用共用原有的栈帧恢复逻辑。只在机器码已经交出完整现场后才允许 GC 移动对象。

[SafepointProbe](../tests/jit/SafepointProbe.java)检查四种情况。长求和循环没有暂停请求时应继续执行。另三组分别通过直接调用、嵌套调用和只执行一次的 OSR 循环进入机器码。工作线程取出数组并清空原来的引用，另一线程反复请求 GC 和线程栈。最后核对数组内容、执行次数、宽数值和栈中的方法名。运行以下两条命令分别验证两种收集器。

```sh
./test.sh --only jit
python3 -B tests/jit.py --tomato target/release/tomato --concurrent-gc
```

目前的恢复点覆盖循环回跳。更多代码失效和去优化设计见 [JIT 设计](jit-redesign.md)。
