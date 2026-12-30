# Inside the Tomato JVM

[Tomato](../README.en.md) · [简体中文](runtime.md) | English

[Exceptions](#tracing-an-exception) · [Heap and classes](#runtime-organization) · [Lambdas](#tracing-a-lambda-call) · [Threads](#threading-examples) · [JMM](#java-memory-model-and-finalization) · [HTTP](#local-http-server) · [Full GC](#full-gc) · [Concurrent GC](#concurrent-gc)

Run commands from the project root after the [quick start](../README.en.md#quick-start).

## Tracing an exception

Start with the bytecode that `javac` generated for `TryCatchTest01.test()`.

```sh
javap -classpath bin/tomato-tests.jar -c tomato.test.TryCatchTest01
```

Here are the relevant instructions and the exception table.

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

Instruction logging is off by default. You can follow the jump from offset 5 to offset 10 in the source.

1. [`idiv`](../src/interpreter/instructions/opcode_math.rs) pops two integers from the operand stack, detects a zero divisor, and reports an `ArithmeticException`.
2. The [interpreter](../src/interpreter/instructions/op_code.rs) passes the error to the [exception dispatcher](../src/exception.rs). Offset 5 lies in the protected range `[3, 7)`, and `ArithmeticException` extends `Exception`, so the table entry matches.
3. The dispatcher clears the frame's operand stack, pushes a reference to the exception, and sets `pc` to 10. The `astore_2` instruction stores the reference in local variable slot 2. Execution continues with the assignment in the `catch` block.

If no handler matches, the dispatcher pops the frame and searches the caller with the same exception object. The caller's `pc` may already point to the next instruction. Each [frame](../src/common/stack_frame.rs) therefore saves `instruction_pc` separately so the dispatcher can check whether the call itself was inside the `try` block.

### Recovering from a stack overflow

How can a `catch` block call another recursive method if the stack is full? [ExceptionFlowTest](../jre/src/tomato/test/ExceptionFlowTest.java) calls `recurse()` until the stack overflows, catches the error, then recursively adds the numbers from 1 to 10.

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

Before pushing a new Java frame, [`push_stack_frame`](../src/common/stack_frame.rs) checks the stack depth. If there are already 1,024 frames, the next call throws `StackOverflowError`. The frames for `main` and the test method count toward the limit, so the exact recursion depth depends on where you start.

The handler lives in `testStackOverflowRecovery()`. By the time the [dispatcher](../src/exception.rs) reaches it, it has popped every `recurse()` frame, leaving room for `sum(10)`. If the recursive method is `synchronized`, each frame popped also releases one level of the reentrant lock.

```sh
cargo run --locked -- tomato/test/ExceptionFlowTest
```

A passing run prints `tomato/test/ExceptionFlowTest passed` ten times. The final three checks verify that the sum is 55, that unwinding synchronized recursion fully releases the lock, and that a child thread can catch an exception and continue independently.

## Runtime organization

[JavaThread](../src/runtime/vm.rs) owns a stack and a local `Vm` with temporary references, allocation state, and resolution caches. The threads share an `Arc<Runtime>`.

```text
JavaThread A → stack A, Vm A ─┐
                              ├─ Runtime → heap, classes, monitors, GC
JavaThread B → stack B, Vm B ─┘
```

Two Java threads can access different objects at the same time. Each static field has its own lock. Each [class](../src/runtime/classes.rs) tracks its initialization state and owner. Recursive access by the owner can proceed. Other threads that need the class initialized wait for the result. Java `synchronized` uses [object monitors](../src/runtime/threads.rs).

### Where do objects and fields live?

My first JVM was in C. I struggled with pointers and memory management, and it crashed. When I switched to Rust, I used a `HashMap` to simulate the heap. It was slow, so I started managing object addresses and field offsets myself.

For `obj.value = 42`, `putfield` has to find both the object and the field within it.

```text
Non-null operand stack reference ref  →  (ref - 1) × 8  →  heap byte offset
Fieldref in the constant pool   →  class, name, descriptor  →  field offset

Field address = object start + 4-byte header + field offset
```

The [heap](../src/runtime/heap.rs) aligns objects to 8 bytes. An ordinary object has a 4-byte header with a 28-bit class ID above four zero bits. Arrays have a second word for the length. The low four bits hold primitive kinds 4–11, reference array kind 12, unresolved kind 13 or multidimensional kind 14. The upper bits identify the component class or a shared multidimensional layout.

For `User { int age; int score; long balance; String name; }`, the class loader places `balance` at an aligned offset while preserving declaration order and reflection indices. The [layout tests](../src/runtime/heap/access_tests.rs) check the values after cloning and collection with both collectors.

| Byte offsets | 0–3 | 4–7 | 8–15 | 16–19 | 20–23 |
| --- | --- | --- | --- | --- | --- |
| Contents | Header | age | balance | score | name reference |

The instance occupies 24 bytes, excluding the string itself. An instance with only one `long` still needs 4 bytes of padding after the header.

- Reference 0 means `null`. Reference 1 points to offset 0. Reference 126 points to offset 1000, so `age` starts at byte 1004. The [start bitmap](../src/runtime/heap/regions.rs) takes one bit per 8 bytes and records published object starts. The collector skips 1 MiB regions without possible headers. Bitmaps and GC metadata live outside the Java heap.
- Identity hashes are assigned on demand. The collector updates the keys when objects move, so default `Object.hashCode` and `System.identityHashCode` stay stable.
- Each thread allocates small objects in a local buffer (TLAB) of up to 16 KiB. A short lock protects refills. Reserved space counts as used. Full GC invalidates all buffers after compaction. Concurrent GC preserves active buffers.
- The interpreter and reflection use an [array view](../src/runtime/heap.rs) to resolve the location, type and length once per operation. Files, sockets and compression use [bulk byte transfers](../src/runtime/heap/bytes.rs) for contiguous `byte[]` arrays and access segmented arrays one element at a time. Blocking operations keep a separate buffer and a pinned reference, then look up the array again on return.
- The interpreter and JIT use aligned atomic accesses. A 32-bit word holds an `int` or a reference. A 64-bit word holds a `long` or `double`. Narrow writes use compare-and-swap to preserve adjacent fields. A Java expression such as `i++` still takes multiple operations.
- The [class loader](../src/classloader/class_loader.rs) starts subclass field offsets at the superclass's `instance_size`, preserving space for private superclass fields. Static field values live in class metadata.
- [Metaspace](../src/runtime/metaspace.rs) starts at the class named by `Fieldref` and searches up the hierarchy by field name and descriptor. [FieldHidingTest](../jre/src/tomato/test/FieldHidingTest.java) and [FieldDescriptorTest](../jre/src/tomato/test/FieldDescriptorTest.java) cover fields with the same name, including fields with different types.

| Question | Source |
| --- | --- |
| How does Tomato find and run `main(String[])`? | [main.rs](../src/main.rs) |
| How are constant pools, methods, fields, and exception tables represented? | [class.rs](../src/classfile/class.rs) |
| How do calls pass arguments, create frames, and return results? | [opcode_invoke.rs](../src/interpreter/instructions/opcode_invoke.rs) · [opcode_return.rs](../src/interpreter/instructions/opcode_return.rs) |
| How does the VM read and write instance and static fields? | [opcode_field.rs](../src/interpreter/instructions/opcode_field.rs) · [opcode_static.rs](../src/interpreter/instructions/opcode_static.rs) |
| How do native methods map to Rust functions? | [native.rs](../src/native/native.rs) dispatches by class name, method name, and descriptor. |

### Does every call look up a method by name?

Consider `invokestatic #7`. The index `#7` refers to the caller's constant pool. On first resolution, the [interpreter](../src/interpreter/instructions/opcode_invoke.rs) resolves the owner with the caller's loader and looks up the declared method by class ID, method name, and descriptor. It saves the class and method indices in the caller's `resolved_methods[7]`. The next call can read `classes[class_id].method_info[method_id]` directly. The [cache test](../tests/method_cache.rs) clears the string lookup table after the first call and verifies that the second still finds the method.

For `invokevirtual` and `invokeinterface`, the receiver's actual class determines the implementation. If the same `list.add(x)` call sees two `ArrayList` instances in a row, it can reuse the first selection. Passing a `LinkedList` requires a new lookup. Each method reference in a calling class caches at most one receiver type. The cache stores indices only and keeps no Java objects alive. Argument checks still run. Null receivers, arrays, and `super` calls bypass this cache.

The descriptor `(JD[I)V` takes a `long`, a `double`, and an `int[]`, occupying five local variable slots. On the first call, the interpreter records the argument positions in the descriptor and the total slot count in `parameter_layouts`. Later calls use those positions to check reference arguments.

A hundred recursive calls create a hundred [frames](../src/common/stack_frame.rs). Each has its own `pc`, local variables, and operand stack. The frames share the bytecode, class name, method name, and descriptor through `Arc<MethodBody>`. Pushing a frame copies only the handle to that shared data.

After a normal return, a thread can reuse the cleared local variable and operand stack buffers. Each thread keeps up to 32 pairs and releases any pair with a combined capacity above 256 slots. The next call resets the locals to uninitialized.

For repeated [`ldc`](../src/interpreter/instructions/opcode_ldc.rs) instructions in a loop, the frame remembers the position and value of the last numeric constant load. A hit pushes the value directly. Strings and class objects still go through the runtime.

### What do allocation and field instructions cache?

Consider `User user = new User();`. The first time the interpreter executes [`new`](../src/interpreter/instructions/opcode_new.rs), it resolves the class, checks access, and caches the class ID under the caller's constant pool entry. Even on a cache hit, the interpreter checks [class initialization](../src/classloader/class_loader.rs), allocates a new object on the [heap](../src/runtime/heap.rs), and pushes its 32-bit compressed reference onto the operand stack.

The constructor has yet to run. [`dup`](../src/interpreter/instructions/opcode_dup.rs) copies the reference at the top of the stack. [`invokespecial`](../src/interpreter/instructions/opcode_invoke.rs) uses one copy to call `User()`. When the constructor returns normally, `astore` saves the remaining reference in the local variable `user`.

If `a.age` and `b.age` use the same constant pool entry, the [instance field instructions](../src/interpreter/instructions/opcode_field.rs) resolve the field offset once. Each access uses its own reference and checks the receiver type, access rights, and restrictions on writing `final` fields.

If `Child.count` is inherited from `Parent`, the [static field instructions](../src/interpreter/instructions/opcode_static.rs) cache the class index of `Parent` and the field name. Each `getstatic` reads the current value, and each `putstatic` checks permission to write a `final` field. A cache hit after failed class initialization still throws `NoClassDefFoundError`.

[Type checks](../src/interpreter/instructions/opcode_instanceof.rs) use the defining loader and class hierarchy or the dimensions and component type in the array header. For instance, each element of an `int[][]` is an `int[]` object. An `int[][]` can be cast to `Object[]` but cannot be cast to `Object[][]`.

### When does Tomato verify bytecode?

Before a class enters the shared class and method tables, the [verifier](../src/classloader/verifier/mod.rs) follows the control flow of every method using types in place of values. For example, `fconst_1` pushes a float and `ireturn` requires an int. These instructions fail verification even in a method that nobody calls. The class's static initializer and main method never run.

The [decoder](../src/classfile/bytecode.rs) marks instruction boundaries. At a branch target, the incoming stack and local variables must agree with the [stack map](../src/classloader/verifier/stack_map.rs). An exception handler starts with one exception on the stack. For older classes without maps, Tomato infers entry types by merging incoming paths. The verifier discards its temporary frames after linking.

### Does loading a class run its static initializer?

The [class loader](../src/classloader/class_loader.rs) uses `find_class` to load and cache metadata. The first active use triggers `init_class`, which runs `<clinit>`. Reading `Child.value` inherited from `Parent` initializes only `Parent`. A subsequent `new Child()` initializes `Child`.

[ClassInitializationTest](../jre/src/tomato/test/ClassInitializationTest.java) covers static field reads and writes, static calls, the initialization flag of `Class.forName`, initialization order for superclasses and interfaces with default methods, and access after a static initializer throws.

### Why can two classes with the same name fail a cast?

[LoaderProbe](../tests/classloader/LoaderProbe.java) loads `probe.Plugin` from the application and two plugins. The application starts with `counter = 1` and each plugin starts at 7. After reflection sets plugin A's counter to 41, calling `value()` on the three objects returns 2, 42 and 8 respectively.

1. The [loader](../src/classloader/loader.rs) checks for a previous binding of the name to the initiating loader. On a miss, Tomato calls the custom loader's Java `loadClass(String)` method. The JDK delegates to the parent first. A plugin can override this order.
2. Delegation records the parent's class ID. Independent calls to `defineClass` in two loaders create separate IDs. Each mirror reports its defining loader. The registry write lock is released before Java callbacks.
3. [Reflection](../src/native/java/lang/reflect.rs), fields, calls, type checks and compiled code preserve this distinction. Both plugins can implement a shared `Service`, but A's `Plugin[]` rejects B's `Plugin`. Conflicting resolutions of a type required to match across method signatures cause a `LinkageError`.

Full GC retains class mirrors, protection domains and registered loaders. Repeatedly creating new loaders accumulates metadata until class unloading is implemented.

## Tracing a lambda call

In [InvokeDynamicTest](../jre/src/tomato/test/InvokeDynamicTest.java), the same lambda expression produces two adders, each with its own value of `n`.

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

1. Find `adder` in the `javap` output. Its `invokedynamic` descriptor is `(I)Ljava/util/function/IntUnaryOperator;`. The argument is `n` and the result is an interface instance. The caller supplies `x` later, when it invokes `applyAsInt`.
2. On first execution, the [interpreter](../src/interpreter/instructions/opcode_invokedynamic.rs) finds the bootstrap method through the constant pool and `BootstrapMethods`. The [lambda linker](../src/classloader/lambda.rs) generates a class implementing `IntUnaryOperator`. The class index, method index, and `pc` identify the call site. Subsequent executions reuse its linkage. Overloaded methods link independently even when their lambdas occur at the same `pc`.
3. Each call to `adder` stores the current `n` in the new object's `arg$0` field. When `applyAsInt` runs, a generated forwarding method reads `arg$0` and passes it along with `x` to the `lambda$...` method generated by `javac`. The collector traces captured references like ordinary instance fields.

Tomato supports Java 8's `LambdaMetafactory.metafactory` and `altMetafactory`, including method references, boxing and unboxing, primitive widening, marker interfaces, and bridge methods. Custom bootstrap methods, mutable call sites, and lambda serialization are unsupported. An unsupported bootstrap method throws `BootstrapMethodError`.

## Threading examples

Calling `run()` directly executes it on the current thread. With `Thread.start()`, the JDK calls the [native `start0` method](../src/native/java/lang/thread.rs) to prepare the entry frame. [Threads::start](../src/runtime/threads.rs) starts an OS thread to execute the target's `run()`. Tomato forwards uncaught exceptions to the JDK's `dispatchUncaughtException()` and calls `Thread.exit()` to clean up thread groups and thread-local variables. After the main thread returns, the process waits for the remaining non-daemon threads.

```sh
cargo run --locked -- tomato/test/OddEvenPrinter
cargo run --locked -- tomato/test/ThreadCounterDemo
cargo run --locked -- tomato/test/ThreadParkTest
python3 -B tests/thread_demos.py
```

[OddEvenPrinter](../jre/src/tomato/test/OddEvenPrinter.java) uses two `Runnable` instances to take turns printing 1 through 100. The [comparison script](../tests/thread_demos.py) runs seven demos on both OpenJDK and Tomato and compares their output. Each process has a 10-second timeout by default. Use `--timeout` to change it.

The [thread and monitor tables](../src/runtime/threads.rs) track state by pinned Java reference. A synchronized method releases its monitor on normal return and when an exception unwinds its frame. Threads flag contested monitors so the interpreter can skip broadcasting on the shared condition variable when releasing an uncontested monitor.

| Call | Effect in an ordinary Java method |
| --- | --- |
| `Thread.sleep(ms)` | Publishes live references for GC and keeps all Java monitors held by the caller. |
| `obj.wait()` | Releases all levels of ownership of `obj`. Restores the previous ownership depth before returning or throwing `InterruptedException`. |
| `obj.notify()` / `notifyAll()` | Wakes one or all waiters. The caller keeps the monitor and the waiters must reacquire it. |
| `LockSupport.park()` | Consumes an available permit or waits for a wakeup or interrupt. Keeps Java monitors while parked and preserves the interrupt flag on return. |
| `LockSupport.unpark(thread)` | Grants a permit even if called before `park()`. At most one permit accumulates. |
| `thread.join()` | The JDK loops over `isAlive()` and `wait()`. Thread termination wakes the waiters. |

[ThreadParkTest](../jre/src/tomato/test/ThreadParkTest.java) checks permits, interrupts, relative and absolute timeouts, `ReentrantLock` contention, and scheduled thread pools. A blocking `park` publishes live references, including the outer stack during class initialization.

A `synchronized native` instance method locks its receiver. A static method locks the declaring class's `Class` object. A thread publishes live references before blocking on the monitor. On return or exception, Tomato releases exactly the level acquired by that call. [SynchronizedNativeTest](../jre/src/tomato/test/SynchronizedNativeTest.java) uses two competing threads to check instance monitors, class monitors, and exception handling during reentry.

`Thread.getStackTrace()` and `Thread.getAllStackTraces()` reuse GC safepoints. A parked thread publishes a compact record of the class, method and bytecode position for each Java frame. A dump copies the records while threads are paused and builds the `StackTraceElement` arrays after they resume. The snapshot does not trigger a collection by itself.

## Java Memory Model and finalization

In [MemoryModelProbe](../tests/concurrency/MemoryModelProbe.java), the sender writes an ordinary field, `payload`, then publishes the message by writing to a `volatile` field, `sequence`. Once the receiver reads the new sequence number, it can see the data written before publication. The receiver writes `ack` when it finishes reading. The sender waits for that acknowledgment before overwriting the message.

[SynchronizationProbe](../tests/concurrency/SynchronizationProbe.java) interrupts a thread in `wait()` while another thread still holds the monitor. The interrupt flag must remain visible until the waiter reacquires the monitor. Once the waiter has restored its original lock count, it clears the flag and throws `InterruptedException`.

Finalization also depends on visibility across threads. Both collectors use the JDK 8 reference queue to pass objects to the `Finalizer` thread, which can see the constructor's writes. [FinalizationProbe](../tests/concurrency/FinalizationProbe.java) blocks that thread, queues two objects that point to each other, triggers three collections and checks that both objects survive intact. A separate object resurrects itself by storing a reference to itself in a static field. The JVM calls its finalizer automatically only once, even if the object becomes unreachable again. Some callbacks may still be pending at JVM exit.

Run the concurrency, GC, Unsafe and JIT checks from the repository root.

```sh
./test.sh --only concurrency concurrent-gc unsafe jit
```

The regular suite runs six programs under the interpreter, regular JIT and tiered JIT with both collectors, for 36 runs. A separate series of tests on macOS arm64 used a 4 MiB heap and included synchronous and asynchronous tiered compilation. Assertion results matched OpenJDK across **960 runs** covering 26 scenarios. The [test matrix](testing.en.md#concurrent-execution-and-full-gc) covers selected thread interleavings. It cannot establish every JMM causality condition.

## Local HTTP server

All six tests require loopback connections. The NIO tests also require a Unix host and the Linux Java 8 class libraries.

- [LoopbackHttpTest](../jre/src/tomato/test/LoopbackHttpTest.java) opens a TCP connection on an ephemeral port, sends a request, receives a response, and closes the connection within one interpreter.
- [ThreadSocketTest](../jre/src/tomato/test/ThreadSocketTest.java) exchanges data between two Java threads.
- [SocketLifecycleTest](../jre/src/tomato/test/SocketLifecycleTest.java) reuses a connection after a read timeout and reads a response after shutting down output.
- [NioSocketTest](../jre/src/tomato/test/NioSocketTest.java) checks nonblocking accept, selector wakeup, switching between read and write events, direct buffers, half-close, and deregistration.
- [NioClientTest](../jre/src/tomato/test/NioClientTest.java) checks blocking and nonblocking connections, refused connections, read timeouts, scatter/gather I/O, asynchronous close and thread interruption.
- [NioDatagramTest](../jre/src/tomato/test/NioDatagramTest.java) checks UDP unicast, sender addresses, datagram truncation, nonblocking receive, selector events and disconnect.

[Channel handling](../src/native/sun/nio/channel.rs) checks the socket error after a connect event because a refused connection can also be writable. While a thread waits in a blocking connect or accept, it monitors a wakeup socket alongside the TCP socket. Closing the wakeup peer lets Java handle cancellation even if no network data arrives.

```sh
cargo run --locked -- tomato/test/LoopbackHttpTest
cargo run --locked -- tomato/test/NioSocketTest
cargo run --locked -- tomato/test/NioClientTest
cargo run --locked -- tomato/test/NioDatagramTest
cargo run --locked -- tomato/test/ThreadSocketTest
cargo run --locked -- tomato/test/SocketLifecycleTest
```

[MyHttpServer2](../jre/src/tomato/test/MyHttpServer2.java) serves requests sequentially on a single thread. It returns a page in Chinese and sets `Content-Length` to the number of UTF-8 bytes. Start it below, run `curl -i http://127.0.0.1:8080/` in another terminal, then press Ctrl+C to stop the server.

```sh
cargo run --locked -- tomato/test/MyHttpServer2
```

### Local HTTPS test

The [test script](../tests/https/run.py) uses Python 3, OpenSSL, and JDK tools to generate a temporary certificate and start an HTTPS server bound to `127.0.0.1`. Install the [full Java 8 runtime](usage.en.md#using-a-full-java-8-runtime) first. Use a release build because the TLS handshake is computationally expensive.

```sh
cargo build --release --locked
install -m 755 target/release/tomato bin/tomato
python3 tests/https/run.py
```

OpenJDK 17 and Tomato each ran the same [Java client](../tests/https/HttpsProbe.java) twice. With a temporary trust store containing the test certificate, both negotiated TLS 1.3 and received HTTP 200 with body `A`. With their default trust stores, both rejected the self-signed certificate. The script leaves the system trust store untouched. This test runs separately from the 25 framework checks.

## Full GC

In the default `-Xgc:full` mode a dedicated thread performs **stop-the-world mark-and-compact collection** over the entire Java heap. The default heap limit is 4 MiB. Pass a byte count to `-Xmx` or use an integer with a case-insensitive `k`, `m`, or `g` suffix. On 64-bit hosts, `-Xmx32g` allows up to 32 GiB minus 8 bytes because zero represents null. Rust allocates metaspace, thread stacks, and GC bookkeeping separately.

```sh
cargo run --locked -- -Xmx256k -verbose:gc tomato/test/FullGcThreadTest
```

The JDK allocates thread groups, system properties, class loaders, and other objects during startup. With Corretto 8 libraries, heaps of 64 KiB and 128 KiB ran out of space before `main`. This demo uses 256 KiB. Here is the first GC entry written to standard error in one run. Exact numbers depend on the environment and thread scheduling.

```text
[Full GC #1] 257056 -> 148296 bytes, Xmx=262144, live=2505, thread=tomato-full-gc
```

There were 5,088 bytes free, too little for the next allocation. The collector reclaimed 108,760 bytes and kept 2,505 objects alive. The `thread` field names the thread that performed the collection.

### How a collection works

1. **Trigger collection.** The [allocator](../src/runtime/heap.rs) checks capacity only on allocation. If an object exactly fills the heap, the allocator writes its header before requesting GC. If it would exceed the limit, the allocator requests GC first and retries. Java code can also call `System.gc()`. The first request starts `tomato-full-gc`, and later requests reuse it.
2. **Publish roots.** The requesting thread [scans](../src/memory/gc.rs) its local variables, operand stacks, temporary references and outer callers of class initializers. Threads publish the same information before blocking on monitors, class initialization, sleep or network I/O.
3. **Wait for safepoints.** The interpreter checks for a pause request every 256 bytecodes. Compiled loops poll for requests. A single frame can publish references from saved slots, while nested calls first restore Java frames. Once all workers have stopped, the collector combines their references with static fields and other roots.
4. **Mark breadth-first.** The [collector](../src/memory/gc.rs) enqueues root references. For each object it dequeues, it follows references in instance fields and arrays. It marks objects when they first enter the queue, so cycles never cause repeated traversal.
5. **Process references.** Explicit GC retains soft targets. Under allocation pressure, eligible soft references are processed with weak references. Clear these references first, then keep all objects awaiting finalization and trace their reachable graphs before examining phantom references. Link deliveries through `discovered` and pass the list to `Reference.pending`. Both collectors use the same [reference processing code](../src/memory/gc.rs). The JDK 8 `Finalizer` thread runs the callbacks and releases the retained references. If a callback resurrects an object, its new roots keep it alive without registering it again.
6. **Compact and resume.** The [collector](../src/runtime/heap/compact.rs) records changes in relocation distance per 1 MiB region. It intersects the start and mark bitmaps to select live objects, updates their fields and array elements as it moves them, and clears the remaining free ranges. It searches the free list only when the object fits in the largest gap left by a pinned object. If any object moves, the collector also rewrites static roots and paused snapshots. Otherwise it skips reference updates and copying, but still clears reclaimed space and its width markers. Threads restore Java references and compiled slots before resuming. Raw values on loan to native routines, allocation paths and blocking calls stay pinned, as do class mirrors, active monitors, live threads and host resource handles. Gaps around pinned objects can be reused. A contiguous allocation can still fail with `OutOfMemoryError` even when the sum of free bytes would suffice.

The [relocation test](../tests/jit/RelocationProbe.java) checks cycles, identity hashes, monitors and array clones. Add `--large-heap` to `tests/jit.py` to exercise sparse arrays beyond 16 GiB on a 64-bit host. Run `cargo test --locked --lib high_address_relocation -- --ignored` to exercise the highest encodable reference.

Once execution resumes, the JDK's `ReferenceHandler` enqueues references or calls `Cleaner.clean()`. If the handler holds `Reference.lock` or the previous list is still pending, the [thread table](../src/runtime/threads.rs) retains subsequent list heads as GC roots. The JDK cleanup callback releases direct buffers. The direct memory limit equals the heap limit, with separate accounting. Callers remain responsible for freeing raw `Unsafe.allocateMemory` allocations.

### What keeps an object alive?

GC roots include references on thread stacks, static reference fields, live thread objects, monitors, class mirrors, string literals, and temporary references held during native calls and multi-step allocations. A string registered dynamically through `String.intern()` can be collected once it loses its other strong references.

In the first [FullGcThreadTest](../jre/src/tomato/test/FullGcThreadTest.java) case, the only reference to an array is a local variable in a waiting thread. The main thread triggers GC through repeated allocation, then wakes the waiting thread. That thread must read the original value and confirm it owns the monitor again. The second case has two threads allocate arrays concurrently and check their results independently. Running this class prints `tomato/test/FullGcThreadTest passed` twice.

[FullGcTest](../jre/src/tomato/test/FullGcTest.java) requests collection while preparing a second method argument, during nested static initialization, and at the deepest point of a recursive call. Each case checks objects still in use on the caller's stack.

```sh
# Check inherited fields, cycles, multidimensional arrays, and object identity after compaction
cargo run --locked -- -Xmx256k tomato/test/FullGcTest

# Fill a small heap with live objects, catch OutOfMemoryError, then allocate again
cargo run --locked -- -Xmx256k tomato/test/FullGcRecoveryTest
```

## Concurrent GC

```sh
./bin/tomato -Xgc:concurrent -Xmx256k -verbose:gc tomato/test/FullGcThreadTest
./test.sh --only concurrent-gc bench-gc
```

The experimental [concurrent collector](../src/memory/concurrent_gc.rs) shares root scanning, breadth-first tracing and reference processing with Full GC. It never switches to Full GC or relocates live objects.

1. Refills trigger a background cycle at 70% heap use. If occupancy stays above that level, the next cycle starts after another quarter of the remaining capacity is consumed. Allocation failure requests collection immediately.
2. The worker activates the write barrier, waits for each running thread to cross a safepoint, then requests stack roots. Threads continue as soon as they respond. Blocked threads have already published their roots. Compiled code responds at loop safepoints or after returning to the interpreter. A late response delays sweeping.
3. Reference writes protect both the old and new values during marking. This covers the interpreter, JIT, static fields, array stores, bulk copies and Unsafe. New allocations survive the current cycle. Some garbage may survive an extra cycle.
4. The worker drains the trace and barrier queues before closing marking under the same lock used by weak reads and dynamic intern lookups. Once closed, those reads cannot return unmarked targets. After reference processing and native handle cleanup the worker zeros dead blocks and releases them in batches.

### Reusing scattered free space

The [allocator](../src/runtime/heap.rs) prefers contiguous blocks. The [free list](../src/memory/free_list.rs) merges adjacent blocks and indexes them by size. When the total available space is sufficient but no single block fits, the allocator reserves the byte count first and then claims multiple blocks. Two 32-byte holes can hold a 48-byte object with 16 bytes left over.

A flag in a separate split bitmap selects a separate segment map. Segment boundaries are 8-byte aligned so individual atomic accesses stay within one segment. Compiled code hands operations that require a contiguous address back to the interpreter for split objects. Physical gaps remain usable. Alignment, thread reservations and segment metadata still cost space.

Only the requesting thread waits for an explicit collection. Allocators can wait for space and can still throw `OutOfMemoryError`. Thread dumps retain their separate global safepoint.

The [latency probe](../tests/concurrency/GcLatency.java) keeps 120,000 arrays live in a 32 MiB heap. One thread requests 20 collections while another repeatedly calls `System.nanoTime()`. The runner excludes one warmup and alternates modes for five measured runs. The median longest sampling gap includes scheduling and clock overhead. It provides no upper bound on pause time.
