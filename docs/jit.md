# 从 Java 操作数栈到机器码

Tomato 默认使用解释器。启用 `-Xjit` 后，先解释执行，热点方法通过 Cranelift 编译，生成的机器码保存在当前虚拟机中供后续调用复用。把虚拟机参数放在主类或 `-jar` 前面。

```sh
./bin/tomato -Xjit -verbose:jit -Xmx512m -jar app.jar
./bin/tomato -Xint -Xmx512m -jar app.jar
```

`-Xint` 优先于 `-Xjit`。`-Xjit-threshold=1000` 是默认阈值，测试时可调低。开启解释器逐指令 Trace 日志会暂停 JIT 执行。这里用 macOS arm64 做了本地验证。

## 一个方法怎样变成机器码

以 [Benchmark.step](../tests/benchmark/Benchmark.java) 为例。

```java
static int step(int x) { return x * 31 + 7; }
```

| Java 字节码 | 编译时模拟的栈，右边为栈顶 | 寄存器里的计算 |
| --- | --- | --- |
| iload_0 | x | 从局部变量 0 读入 x |
| bipush 31 | x, 31 | 常量 31 |
| imul | v1 | v1 = x * 31 |
| bipush 7 | v1, 7 | 常量 7 |
| iadd | v2 | v2 = v1 + 7 |
| ireturn | 空 | 把 v2 交给原来的返回逻辑 |

[编译器](../src/jit/compiler.rs) 只在翻译时模拟压栈和出栈。v1、v2 是虚拟寄存器，Cranelift 决定物理寄存器和机器指令。分支汇合时，各条路径把局部变量和栈值作为参数传给目标代码块。可以用 `RUST_LOG=tomato::jit=debug` 查看生成的中间表示。

[方法调用](../src/interpreter/instructions/opcode_invoke.rs) 仍负责分派、检查参数和创建栈帧。达到阈值时，[JIT 入口](../src/jit/mod.rs) 尝试编译整个方法。如果一条分支暂时无法编译，可以只在走到这条分支时回到解释器。如果没有一条能编译到返回的路径，就放弃整方法编译。首次执行机器码后，`-verbose:jit` 会向标准错误打印一次执行记录。`method` 表示整方法入口，`loop` 表示循环入口，`pc` 是字节码区间，`bytes` 是机器码大小。

## 只调用一次也能编译吗

可以。[解释器](../src/interpreter/instructions/op_code.rs) 在回跳时采样，每 32 次回跳更新热点计数。循环入口的操作数栈为空时，可以拿着当前局部变量直接切到机器码执行，这叫栈上替换（OSR）。例如 `Benchmark.sample` 里有计时和打印，无法整方法编译，里面的整数循环仍能单独编译。

已经判定无法整方法编译时，后续调用直接进入解释器。每个解释器还会记住已拒绝的循环位置，后续采样不再为它获取 VM 锁。同一个方法里的其他循环仍可单独编译。

机器码执行期间持有现有的 VM 锁。每累计 4096 次可能向后跳转的分支，就把当前状态写回 Java 栈帧，返回解释器，给 GC 和其他线程运行的机会。编译本身也持锁，大型应用启动和并发任务可能变慢。

## 缓存满了怎么办

方法和循环共用一个缓存，默认同时保留 1024 个机器码入口。可以用 `-Xjit-cache-entries=2048` 调整容量。这个数字按入口计数，每段机器码的大小不同，占用的是 Java 堆以外的内存。编译阈值仍由 `-Xjit-threshold` 单独控制。

假设缓存只有两个位置，启动时编译了 A 和 B。启动结束后还在使用 A，B 已经很久没有执行。此时 C 达到热点阈值并编译成功，JIT 就用 C 替换 B，释放 B 的机器码。以后 B 再次被频繁调用，仍能重新编译。编译失败不会挤掉已有的代码。

每次运行机器码有进展时，JIT 记录一次使用顺序。只有缓存满且新代码已经编译成功时，才扫描缓存找最久没用的入口。每段机器码独占一个 Cranelift 模块，替换和执行都在同一把 VM 锁内完成。内联使用被调用方的字节码，因此淘汰一个入口不会使其他入口的代码失效。

用 `-verbose:jit` 看日志时，同一方法被淘汰再编译后会再次打印。累计记录可以超过缓存容量。[缓存测试](../tests/jit/CacheProbe.java) 把容量设为 2，检查活跃方法能保留、冷方法和循环被淘汰后都能重新编译。

## 方法调用怎样内联

[自定义类测试](../tests/jit/GenericProbe.java) 里有一个用链表处理冲突的索引。调用方循环执行下面这行代码。

```java
sum += index.find(keys[i]);
```

1. 解释器先执行几次，记下这个调用点实际调用了哪个方法。
2. 编译循环时，JIT 取出 `find` 的 Java 字节码，沿用编译调用方的逻辑。读取数组、沿着 `next` 字段找下一个节点、判断键是否相同，这些操作都能编进同一段机器码。找到和没找到时的两个返回值会汇合到调用方的加法指令。
3. 运行时如果换了另一种实际类型，机器码在调用前退出，解释器重新分派。这样子类重写的方法也能生效。

[基准](../tests/benchmark/Compare.java) 里的 `map.get(keys[i & 1023])` 和 `text.append(i)` 也走这套流程。JIT 不需要知道哈希表如何查桶、字符串怎样拼接。它根据当前虚拟机解析出的类和字段偏移访问对象，不缓存堆地址。

### 已经写过的字段会重复写吗

`GenericProbe.Scale.apply` 先更新计数和总和，再调用 `divide`。如果除数为零时从方法开头重跑，计数会多加一次。为此，[编译器](../src/jit/compiler.rs) 在可能退出的位置记录各层局部变量和操作数栈。[运行时](../src/jit/mod.rs) 只在退出时补回内联的栈帧，从除法指令继续，让解释器负责抛出和传播异常。

`-verbose:jit` 中的 `exit` 只表示首次执行的结果。`return` 表示机器码执行到了方法返回，`loop-end` 表示执行到循环区间的结尾，`resume` 表示回到解释器继续执行。看到编译记录并不能说明之后每次调用都跑完了机器码。

## 机器码怎样读取对象

例如 `sum += obj.value`，编译时能确定字段的偏移。运行时，机器码通过对象编号查地址表，找到对象在堆里的位置，检查对象类型，再从对象头后面读出字段。若已内联的 getter 使用同一个对象和同一个类，就可以沿用调用处已经检查过的偏移。访问子类继承的字段时仍会请运行时确认继承关系。数组的下标、元素类型和维度也要检查，失败时回到原字节码处理。

GC 压缩可能移动对象。每次进入机器码都重新取得当前堆和地址表，缓存中只保存机器码和字段布局信息。机器码运行时持有 VM 锁，不会触发 Java 对象分配。对基本类型字段和数组的写入会按堆的大端字节序存储，引用写入仍由解释器处理。

## 支持范围

- 支持常见数值运算和转换、条件、循环、两种 switch、多处返回和引用比较。数组长度、基本类型数组读写和引用数组读取都可以直接生成[堆访问指令](../src/jit/compiler/heap.rs)。
- [对象操作](../src/jit/runtime.rs)支持普通实例字段读取、非 final 基本类型实例字段写入、已初始化类的已解析静态字段读取，以及已加载且可访问类型的 `checkcast` 和 `instanceof`。volatile 字段、写引用字段等操作交回解释器。
- 支持内联已解析的静态、虚、接口和特殊调用，排除构造器、同步方法和带异常表的方法。每次最多内联 6 层，每个被内联方法最多 192 字节，累计最多 1536 字节。实际接收者类型变化时回退，目前每个调用点只按一种类型内联。
- 少量不分配 Java 对象、不阻塞、不会回调 Java 的 Native 调用复用[解释器的绑定](../src/native/native.rs)，包括浮点位转换和一维基本类型数组的 `System.arraycopy`。引用数组复制可能只完成一部分就抛异常，仍由解释器执行。
- 对象分配、显式抛异常等路径会回到解释器。不能解码的指令（如 `wide`）会阻止所在区域编译。顶层编译区间最多 2048 字节、128 个跳转标签，所有活跃栈帧合计最多 256 个临时槽。

## 验证与测量

先按 [快速运行](../README.md#快速运行) 准备运行库。性能对比使用同一个优化版二进制文件。

```sh
cargo build --release --locked
python3 tests/jit.py --tomato target/release/tomato
python3 tests/benchmark/run.py --tomato target/release/tomato --rounds 100000 --samples 7
python3 tests/benchmark/run.py --tomato target/release/tomato --rounds 100000 --samples 7 --jit
python3 tests/benchmark/compare.py --tomato target/release/tomato --jit
python3 tests/benchmark/compare.py --tomato target/release/tomato --jit --generic
python3 tests/benchmark/compare.py --tomato target/release/tomato --jit --access
```

`--access` 用[同一段计算](../tests/benchmark/AccessCost.java)比较局部变量、字段、getter 和数组读取。每个任务循环 2000 次，读取的值保持不变。时间包含循环和算术，不能当作单次内存访问的延迟。原始结果保存在 `target/benchmark-access-jit.csv`。

`--generic` 单独运行[自定义类基准](../tests/benchmark/GenericBench.java)，依次做 4096 次链表查找、256 次字符写入、4096 次接口调用。带 `--jit` 时原始样本保存在 `target/benchmark-generic-jit.csv`。

[专项测试](../tests/jit.py) 将同一份 Java 8 字节码交给 OpenJDK、Tomato 解释器和 Tomato JIT，核对输出、机器码命中、回退和 Full GC。自定义类测试还要求指定入口的首次执行记录包含 `exit=return`。[库调用测试](../tests/jit/LibraryProbe.java) 覆盖哈希冲突、实际接收者改变、错误类型、扩容、空值和 GC 后复用。普通基准只计算预热后的耗时。四组对照的原始样本保存在 `target/benchmark-jit.csv`。参考 [Cranelift JIT 示例](https://github.com/bytecodealliance/wasmtime/blob/main/cranelift/jit/examples/jit-minimal.rs) 和 [JITModule 文档](https://docs.rs/cranelift-jit/0.133.3/cranelift_jit/struct.JITModule.html)。
