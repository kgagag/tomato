# Tomato

[简体中文](README.md) | English

Tomato is a Java 8 virtual machine I wrote in Rust. It reads bytecode from `.class` files, interprets one instruction at a time, and manages its own Java heap, threads, and garbage collector.

**Tomato runs a [Spring Boot 2.7.18 web application](#spring-boot-web).** Embedded Tomcat listens on a local port, Spring MVC routes `GET /hello?name=Tomato` to a controller, and the client gets HTTP 200 with the body `Hello Tomato`. The demo bundles the application and its dependencies in a single flat JAR. Boot's nested JAR format is still unsupported.

For a smaller example, [start two threads](#quick-start) or limit the heap to 256 KiB and [watch a Full GC](#full-gc).

## Why write my own JVM?

**I wanted to do well in interviews and land a job.**

I'm a Java developer. I tried writing my first JVM in C while I was still figuring out pointers. Managing memory myself was more than I could handle, and the whole thing crashed.

I started over in Rust. My first Rust version used a `HashMap` to simulate the heap. It was slow, so I switched to a contiguous block of memory and started calculating field offsets and tracking object addresses myself.

If an interviewer asks me “What happens when the JVM executes `new`?”, I want to be able to walk through my own code and show when the class gets initialized, how the VM allocates the object, and how the reference ends up on the operand stack.

## Where to start

| Topic | What to try |
| --- | --- |
| Bytecode and exceptions | [Follow `1 / 0` into a `catch` block](#tracing-an-exception) |
| Recursion | [Recover from a stack overflow](#recovering-from-a-stack-overflow) and see when frames and locks are released |
| Lambdas and method references | [Trace a lambda call](#tracing-a-lambda-call) to see how `invokedynamic` captures a variable |
| Threads | [Run the threading examples](#threading-examples) to see OS threads execute Java code and compete for monitors |
| Memory | [Watch the GC thread pause the interpreter, mark objects breadth-first, and compact the heap](#full-gc) |
| Networking | [Open a page served by Java](#local-http-server) in a browser or with curl |
| Spring Web | [Send a request to embedded Tomcat](#spring-boot-web) from a separate client |
| RuoYi | [Start the RuoYi admin application](#ruoyi-support) and check the login page |
| Spring container | [Test constructor injection, `@Configuration`, `@Bean`, and `@Autowired`](#spring-ioc) |
| Databases | [Exercise TLS, transactions, mapper proxies, XML mappings, and dynamic SQL](#mysql-jdbc-and-mybatis) |
| Libraries | [Check tested versions and features](#tested-frameworks-and-libraries) for Jackson, Fastjson2, OkHttp, Hutool, Apache POI, and more |
| Compatibility | [Compare results with OpenJDK](#differential-testing-with-openjdk) on identical Java 8 bytecode |
| Performance | [Compare two Tomato builds with OpenJDK](#benchmarks) in interpreted and default modes |

## Quick start

Install stable Rust, a JDK, and Maven. The repository includes a Java 8 [rt.jar](jre/lib/rt.jar), so you can compile the examples to Java 8 bytecode with JDK 17. These commands have been tested on macOS with OpenJDK 17.

```sh
git clone https://gitee.com/dogqin/tomato.git
cd tomato
./build.sh
./bin/tomato tomato/test/ThreadCounterDemo
```

[ThreadCounterDemo](jre/src/tomato/test/ThreadCounterDemo.java) starts two threads. Each calls a synchronized method 1,000 times on the same instance. The main thread waits for both with `join()`. Look for `synchronized count=2000`.

[build.sh](build.sh) puts the interpreter, the original Java 8 class library, and a separate test JAR in `bin/`. On macOS you can also double-click [build.command](build.command) in Finder. On Windows, run [build.bat](build.bat) from the project root, then run `bin\tomato.exe tomato/test/ThreadCounterDemo`.

Run the examples from the project root. Use slashes in class names and put VM options before the main class.

```sh
# Catch division by zero
./bin/tomato tomato/test/TryCatchTest01

# Watch a waiting thread and concurrent allocations on a 256 KiB heap
./bin/tomato -Xmx256k -verbose:gc tomato/test/FullGcThreadTest

# Run all registered Java regression tests
./bin/tomato tomato/test/Test
```

If you omit the main class, Tomato runs `tomato/test/Test`. The launcher respects `RUST_LOG` and `RUST_BACKTRACE`. To see elapsed time, try `RUST_LOG=info ./bin/tomato tomato/test/ThreadCounterDemo`.

You can also run a Java 8 application JAR with a `Main-Class` entry. Both forms pass the remaining arguments to `main(String[] args)`.

```sh
./bin/tomato -jar app.jar 番茄 "hello world"
./bin/tomato app.jar 番茄 "hello world"
```

The launcher reads the main section of the manifest, including continuation lines. It exits with status 2 if the JAR path is missing, the file cannot be opened, or the main class declaration cannot be read. Package application classes and dependencies in the same JAR. JDK 8 resource lookup can use the manifest's `Class-Path` to let Spring scan a directory for components. The launcher cannot run nested Spring Boot JARs directly.

After changing Rust code, use `cargo run --locked -- tomato/test/Test` to compile and run the latest version. After changing Java code, run `./build.sh` again to rebuild `tomato-tests.jar`.

### Building without Maven

With Cargo and a JDK installed, run these commands from the project root. This workflow starts the interpreter through Cargo. In later examples, replace `./bin/tomato` with `cargo run --locked --`.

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

### Why are there two JARs?

Tomato interprets the Java 8 standard library's bytecode directly. For example, the JDK checks for repeated calls to `Thread.start()`, manages thread groups, and implements `join()`. When execution reaches a native method such as `start0()`, the interpreter calls [Rust code](src/native/native_thread.rs) to create the OS thread.

The [class loader](src/classloader/class_loader.rs) looks in the working directory, `bin/`, and the directory containing the executable. It searches the standard library first, then selects one application JAR based on how you started Tomato. The old `rt-mod.jar` is no longer loaded.

| File | Purpose |
| --- | --- |
| `rt.jar` | Bundled Java 8 standard library. A matching `lib/rt.jar` takes precedence when installed. |
| `lib/jce.jar`, `lib/jsse.jar`, `lib/resources.jar`, `lib/ext/sunjce_provider.jar` | Cryptography, TLS, and standard library resources, when installed |
| `lib/charsets.jar`, `lib/ext/bcprov.jar` | Optional character sets and the Bouncy Castle security provider |
| `tomato-tests.jar` | [Java tests](jre/src/tomato/test) loaded when you specify a main class or use the default |
| `-jar app.jar` | Loads application classes, dependencies, and resources from `app.jar`. No test JAR is required. |

During [startup](src/runtime/vm.rs), Tomato registers the main thread early so `Thread.currentThread()` can return it during construction. It calls the JDK's `ThreadGroup` and `Thread` constructors, runs `System.initializeSystemClass()` to set up system properties and standard streams, then initializes the system class loader before entering `main`.

At build time, [RuntimeData](jre/tools/RuntimeData.java) copies time zone and currency data into `bin/lib/` and converts newer currency tables to the v2 format required by Java 8. A full JDK supplies XML serialization resources in `lib/resources.jar`. If that file is missing, the build adds encoding tables, entity tables, and default output properties to `tomato-tests.jar`. At runtime, `java.home` points to the parent of `lib/`. Include `lib/` when copying the installation.

### Using a full Java 8 runtime

The bundled `rt.jar` comes from Windows. It runs the entire `tomato/test/Test` suite on macOS, but its `WindowsFileSystem` cannot interpret a Unix working directory. For the NIO differential tests, cryptography, HTTPS, and the full framework suite on macOS, point the build at an extracted **Linux JDK 8 or JRE 8**. Your local JDK still compiles the code. Tomato reads only the libraries and data files from the Linux distribution.

```sh
TOMATO_JAVA8_HOME=/path/to/jdk8 ./build.sh
```

The build copies JCE, SunJCE, `java.security`, and the cryptography policy files. If the distribution includes JSSE, the build also installs its matching `rt.jar`, `jsse.jar`, `resources.jar`, trust store, time zone data, and currency tables under `bin/lib/`. JSSE depends on internal JDK APIs that vary between releases, so each run uses a single `rt.jar`. Tomato still interprets the bytecode itself.

This setup has been tested on macOS with the Linux distribution of Amazon Corretto 8. The repository does not ship these optional files. Subsequent builds reuse them. To restore the defaults, move `bin/lib/` to a backup location, unset `TOMATO_JAVA8_HOME` and `TOMATO_BCPROV_JAR`, and rerun `./build.sh`.

If a Java change seems to have no effect, check for an older `tomato-tests.jar` in the project root. It takes precedence over the one in `bin/`. Cargo only builds the Rust code.

## Spring Boot Web

[BootChecks.java](tests/frameworks/BootChecks.java) uses `@SpringBootApplication` to start embedded Tomcat 9.0.83. Spring MVC 5.3.39 calls this method with a parameter from the HTTP request.

```java
@GetMapping("/hello")
public String hello(@RequestParam("name") String name) {
    return "Hello " + name;
}
```

### Automated check

The macOS setup uses JDK 17, Maven, Rust, Python 3, and curl. Replace the path on the first line with the directory containing your extracted [Linux JDK 8 or JRE 8](#using-a-full-java-8-runtime). Skip that line if you have already installed the libraries.

```sh
TOMATO_JAVA8_HOME=/path/to/jdk8 ./build.sh
cargo build --release --locked --bin tomato
python3 -B tests/frameworks/boot.py --download
```

[boot.py](tests/frameworks/boot.py) fetches missing dependencies from Maven Central and packages the application, its dependencies, and a merged `META-INF/spring.factories` into one temporary JAR. It runs the same JAR on OpenJDK and then on Tomato, each with a 128 MiB heap limit. Omit `--download` once the dependencies are cached.

A Python client sends three requests to each server, checks HTTP 200 and the response body each time, then requests shutdown and checks the exit status. A successful Tomato run prints the following lines.

```text
tomato
tomato/test/BootHttpTomato passed
tomato/test/BootHttpSpring passed
tomato/test/BootHttpAgain passed
tomato/test/BootClose passed
```

### Trying it in a browser or with curl

The automated check deletes its temporary JAR. To keep a copy for manual testing, run the same packaging code from the project root. If you already have `target/boot-web.jar`, just run the last command.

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

The server listens only on `127.0.0.1`. If the console prints `PORT=58933`, run the following command in another terminal or paste the URL into your browser. Substitute the actual port from your console.

```sh
curl -i 'http://127.0.0.1:58933/hello?name=Tomato'
```

Press Enter in the server terminal to stop Tomcat. The message `tomato/test/BootClose passed` confirms that the application context closed.

### How a request reaches the controller

1. Tomcat accepts a connection through `ServerSocketChannel`. [Tomato's NIO implementation](src/native/native_channel.rs) waits for network events with the host's `poll`. It releases the VM lock while waiting so other Java threads can run.
2. Tomcat parses the request and hands it to Spring MVC's `DispatcherServlet`. Spring MVC matches `/hello` and passes the `name` query parameter to `hello()`.
3. Tomato executes the method's bytecode and returns a string. Spring MVC writes it to the response, and Tomcat sends it to the client over the network channel.

**Known limitations.** The test uses a flat JAR. Nested dependencies under `BOOT-INF/lib` are unsupported. One cold start failed with `Contended monitor during nested class initialization` when threads competed for a lock during `SimpleFormatter` initialization. The next eight cold starts passed, but the [class initialization limitation](#current-limitations) remains.

## RuoYi support

Tomato has started `RuoYiApplication` from [RuoYi 4.8.4](https://github.com/yangzongzhuan/RuoYi/tree/cb0a9123cb9a95ea0dc2755387b111e34b0ad905) on the `springboot2` branch. Spring initialized Shiro, MyBatis, and Druid and connected to a local MySQL instance. Embedded Tomcat served the login form at `GET /login` on port 8089 with HTTP 200.

Three additional checks passed on both Tomato and OpenJDK 17 using identical Java 8 bytecode.

| Method or class | What the test checks |
| --- | --- |
| `SysMenuServiceImpl.getChildPerms()` | Four shuffled menu entries form a three-level tree with the expected sibling order. |
| `SysUser.isAdmin()` | User ID 1 returns `true` and ID 2 returns `false`. |
| `AjaxResult` | Success, warning, and error statuses are correct. A successful response preserves the menu tree in `data`. |

Running the original `ruoyi-admin.jar` directly still fails in Spring Boot's `JarLauncher` with `Unable to determine code source archive`. The [packaging script](tests/frameworks/ruoyi.py) combines application and dependency classes into a flat JAR, merges Spring configuration, and extracts resources for scanning. It preserves RuoYi's bytecode, sets a separate log directory, configures Ehcache for in-memory storage, and adds a CAPTCHA image endpoint.

Install the [full Java 8 runtime](#using-a-full-java-8-runtime) first. The commands assume that RuoYi is in a sibling directory, you have built it with Maven and created the database tables, and the local data source is configured in a private file outside Tomato. Choose a new output directory.

```sh
python3 tests/frameworks/ruoyi.py ../RuoYi/ruoyi-admin/target/ruoyi-admin.jar target/ruoyi-web
config="$(cd ../RuoYi/.local && pwd)/local.properties"
cd target/ruoyi-web
../../bin/tomato -Xmx512m -jar "$PWD/ruoyi.jar" \
  --server.address=127.0.0.1 --server.port=8089 \
  --spring.config.additional-location="file:$config" \
  --logging.config=classpath:logback.xml --ruoyi.profile="$PWD/upload"
```

Once you see `若依启动成功` (“RuoYi started successfully”), open the [login page](http://localhost:8089/login). The first session can take several minutes while the user agent library loads its browser detection rules.

**CAPTCHA rendering for the local demo.** Tomato lacks the AWT font and drawing APIs that Kaptcha needs. At packaging time the host JDK [generates glyphs](tests/frameworks/ruoyi/BuildGlyphs.java). At runtime, a [demo controller](tests/frameworks/ruoyi/TomatoCaptchaController.java) handles CAPTCHA requests with a `type` parameter. It uses RuoYi's Kaptcha configuration to generate the challenge and stores the answer in the existing session for Shiro to verify. The [renderer](tests/frameworks/ruoyi/CaptchaPng.java) generates a 160 × 60 PNG on Tomato.

From the project root, run `python3 tests/frameworks/ruoyi/check.py` to check the image format and caching behavior for arithmetic challenges, refreshes, and character challenges. The script never submits the login form.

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

1. [`idiv`](src/interpreter/instructions/opcode_math.rs) pops two integers from the operand stack, detects a zero divisor, and reports an `ArithmeticException`.
2. The [interpreter](src/interpreter/instructions/op_code.rs) passes the error to the [exception dispatcher](src/exception.rs). Offset 5 lies in the protected range `[3, 7)`, and `ArithmeticException` extends `Exception`, so the table entry matches.
3. The dispatcher clears the frame's operand stack, pushes a reference to the exception, and sets `pc` to 10. The `astore_2` instruction stores the reference in local variable slot 2. Execution continues with the assignment in the `catch` block.

If no handler matches, the dispatcher pops the frame and searches the caller with the same exception object. The caller's `pc` may already point to the next instruction. Each [frame](src/common/stack_frame.rs) therefore saves `instruction_pc` separately so the dispatcher can check whether the call itself was inside the `try` block.

### Recovering from a stack overflow

How can a `catch` block call another recursive method if the stack is full? [ExceptionFlowTest](jre/src/tomato/test/ExceptionFlowTest.java) calls `recurse()` until the stack overflows, catches the error, then recursively adds the numbers from 1 to 10.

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

Before pushing a new Java frame, [`push_stack_frame`](src/common/stack_frame.rs) checks the stack depth. If there are already 1,024 frames, the next call throws `StackOverflowError`. The frames for `main` and the test method count toward the limit, so the exact recursion depth depends on where you start.

The handler lives in `testStackOverflowRecovery()`. By the time the [dispatcher](src/exception.rs) reaches it, it has popped every `recurse()` frame, leaving room for `sum(10)`. If the recursive method is `synchronized`, each frame popped also releases one level of the reentrant lock.

```sh
cargo run --locked -- tomato/test/ExceptionFlowTest
```

A passing run prints `tomato/test/ExceptionFlowTest passed` ten times. The final three checks verify that the sum is 55, that unwinding synchronized recursion fully releases the lock, and that a child thread can catch an exception and continue independently.

## Runtime organization

Each Java thread has its own stack. Threads can compute on local data concurrently. Access to the heap and metaspace requires the same shared runtime lock.

```text
JavaThread A                       JavaThread B
  Frames, locals, operand stacks     Frames, locals, operand stacks
       │                                  │
       └────────────────┬─────────────────┘
                        ▼
                 Arc<Mutex<Vm>>
                  ├── Metaspace   Classes, methods, static fields
                  └── Heap        Objects, arrays, object ID → address map
```

In [vm.rs](src/runtime/vm.rs), `Arc` lets several threads share the same `Vm`. The `Mutex` gives one thread at a time access to it. Java's `synchronized` uses [object monitors](src/runtime/threads.rs). A thread can release the runtime lock while keeping a Java monitor, for example when it calls `Thread.sleep()` inside a synchronized method.

For `obj.value = 42`, `putfield` has to find both the object and the field within it.

```text
Object ID on the operand stack  →  address_map[id]  →  object start
Fieldref in the constant pool   →  class, name, descriptor  →  field offset

Field address = object start + 6-byte header + field offset
```

- The [heap](src/runtime/heap.rs) stores objects and arrays in a `Vec<u8>`. An ordinary object has a 2-byte mark area and a 4-byte class ID. Allocation sizes are rounded up to a multiple of 8 bytes. Reference 0 means `null`.
- The [class loader](src/classloader/class_loader.rs) starts subclass field offsets at the superclass's `instance_size`, preserving space for private superclass fields. Static field values live in class metadata.
- [Metaspace](src/runtime/metaspace.rs) starts at the class named by `Fieldref` and searches up the hierarchy by field name and descriptor. [FieldHidingTest](jre/src/tomato/test/FieldHidingTest.java) and [FieldDescriptorTest](jre/src/tomato/test/FieldDescriptorTest.java) cover fields with the same name, including fields with different types.

| Question | Source |
| --- | --- |
| How does Tomato find and run `main(String[])`? | [main.rs](src/main.rs) |
| How are constant pools, methods, fields, and exception tables represented? | [class.rs](src/classfile/class.rs) |
| How do calls pass arguments, create frames, and return results? | [opcode_invoke.rs](src/interpreter/instructions/opcode_invoke.rs) · [opcode_return.rs](src/interpreter/instructions/opcode_return.rs) |
| How does the VM read and write instance and static fields? | [opcode_field.rs](src/interpreter/instructions/opcode_field.rs) · [opcode_static.rs](src/interpreter/instructions/opcode_static.rs) |
| How do native methods map to Rust functions? | [native.rs](src/native/native.rs) dispatches by class name, method name, and descriptor. |

### Does every call look up a method by name?

Consider `invokestatic #7`. The index `#7` refers to the caller's constant pool. On first resolution, the [interpreter](src/interpreter/instructions/opcode_invoke.rs) looks up the declared method by class name, method name, and descriptor. It saves the class and method indices in the caller's `resolved_methods[7]`. The next call can read `classes[class_id].method_info[method_id]` directly. The [cache test](tests/method_cache.rs) clears the string lookup table after the first call and verifies that the second still finds the method.

For `invokevirtual` and `invokeinterface`, the receiver's actual class determines the implementation. If the same `list.add(x)` call sees two `ArrayList` instances in a row, it can reuse the first selection. Passing a `LinkedList` requires a new lookup. Each method reference in a calling class caches at most one receiver type. The cache stores indices only and keeps no Java objects alive. Argument checks still run. Null receivers, arrays, and `super` calls bypass this cache.

The descriptor `(JD[I)V` takes a `long`, a `double`, and an `int[]`, occupying five local variable slots. On the first call, the interpreter records the argument positions in the descriptor and the total slot count in `parameter_layouts`. Later calls use those positions to check reference arguments.

A hundred recursive calls create a hundred [frames](src/common/stack_frame.rs). Each has its own `pc`, local variables, and operand stack. The frames share the bytecode, class name, method name, and descriptor through `Arc<MethodBody>`. Pushing a frame copies only the handle to that shared data.

After a normal return, a thread can reuse the cleared local variable and operand stack buffers. Each thread keeps up to 32 pairs and releases any pair with a combined capacity above 256 slots. The next call resets the locals to uninitialized.

For repeated [`ldc`](src/interpreter/instructions/opcode_ldc.rs) instructions in a loop, the frame remembers the position and value of the last numeric constant load. A hit pushes the value directly without acquiring the runtime lock. Strings and class objects still go through the runtime.

### What do allocation and field instructions cache?

The first time [`new`](src/interpreter/instructions/opcode_new.rs) executes for `new User()`, it resolves the class, checks access, and saves the class index under the caller's constant pool entry. Every execution still checks initialization and allocates a distinct object.

If `a.age` and `b.age` use the same constant pool entry, the [instance field instructions](src/interpreter/instructions/opcode_field.rs) resolve the field offset once. Each access uses its own object ID and checks the receiver type, access rights, and restrictions on writing `final` fields.

If `Child.count` is inherited from `Parent`, the [static field instructions](src/interpreter/instructions/opcode_static.rs) cache the class index of `Parent` and the field name. Each `getstatic` reads the current value, and each `putstatic` checks permission to write a `final` field. A cache hit after failed class initialization still throws `NoClassDefFoundError`.

[Type checks](src/interpreter/instructions/opcode_instanceof.rs) read the existing class name or the dimensions and element type in the array header. For instance, each element of an `int[][]` is an `int[]` object. An `int[][]` can be cast to `Object[]` but cannot be cast to `Object[][]`.

### Does loading a class run its static initializer?

The [class loader](src/classloader/class_loader.rs) uses `find_class` to load and cache metadata. The first active use triggers `init_class`, which runs `<clinit>`. Reading `Child.value` inherited from `Parent` initializes only `Parent`. A subsequent `new Child()` initializes `Child`.

[ClassInitializationTest](jre/src/tomato/test/ClassInitializationTest.java) covers static field reads and writes, static calls, the initialization flag of `Class.forName`, initialization order for superclasses and interfaces with default methods, and access after a static initializer throws. Tomato currently shares a single class cache across all loaders. Custom class loader isolation is unsupported.

## Tracing a lambda call

In [InvokeDynamicTest](jre/src/tomato/test/InvokeDynamicTest.java), the same lambda expression produces two adders, each with its own value of `n`.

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
2. On first execution, the [interpreter](src/interpreter/instructions/opcode_invokedynamic.rs) finds the bootstrap method through the constant pool and `BootstrapMethods`. The [lambda linker](src/classloader/lambda.rs) generates a class implementing `IntUnaryOperator`. The class index, method index, and `pc` identify the call site. Subsequent executions reuse its linkage. Overloaded methods link independently even when their lambdas occur at the same `pc`.
3. Each call to `adder` stores the current `n` in the new object's `arg$0` field. When `applyAsInt` runs, a generated forwarding method reads `arg$0` and passes it along with `x` to the `lambda$...` method generated by `javac`. The collector traces captured references like ordinary instance fields.

Tomato supports Java 8's `LambdaMetafactory.metafactory` and `altMetafactory`, including method references, boxing and unboxing, primitive widening, marker interfaces, and bridge methods. Custom bootstrap methods, mutable call sites, and lambda serialization are unsupported. An unsupported bootstrap method throws `BootstrapMethodError`.

## Threading examples

Calling `run()` directly executes it on the current thread. With `Thread.start()`, the JDK calls the [native `start0` method](src/native/native_thread.rs) to prepare the entry frame. [Threads::start](src/runtime/threads.rs) starts an OS thread to execute the target's `run()`. Tomato forwards uncaught exceptions to the JDK's `dispatchUncaughtException()` and calls `Thread.exit()` to clean up thread groups and thread-local variables. After the main thread returns, the process waits for the remaining non-daemon threads.

```sh
cargo run --locked -- tomato/test/OddEvenPrinter
cargo run --locked -- tomato/test/ThreadCounterDemo
cargo run --locked -- tomato/test/ThreadParkTest
python3 -B tests/thread_demos.py
```

[OddEvenPrinter](jre/src/tomato/test/OddEvenPrinter.java) uses two `Runnable` instances to take turns printing 1 through 100. The [comparison script](tests/thread_demos.py) runs seven demos on both OpenJDK and Tomato and compares their output. Each process has a 10-second timeout by default. Use `--timeout` to change it.

The [thread and monitor tables](src/runtime/threads.rs) track state by Java object ID. A synchronized method releases its monitor on normal return and when an exception unwinds its frame. Threads flag contested monitors so the interpreter can skip broadcasting on the shared condition variable when releasing an uncontested monitor.

| Call | Effect in an ordinary Java method |
| --- | --- |
| `Thread.sleep(ms)` | Releases the runtime lock and keeps all Java monitors held by the caller. |
| `obj.wait()` | Releases the runtime lock and all levels of ownership of `obj`. Restores the previous ownership depth before returning or throwing `InterruptedException`. |
| `obj.notify()` / `notifyAll()` | Wakes one or all waiters. The caller keeps the monitor and the waiters must reacquire it. |
| `LockSupport.park()` | Consumes an available permit or waits for a wakeup or interrupt. Keeps Java monitors while parked and preserves the interrupt flag on return. |
| `LockSupport.unpark(thread)` | Grants a permit even if called before `park()`. At most one permit accumulates. |
| `thread.join()` | The JDK loops over `isAlive()` and `wait()`. Thread termination wakes the waiters. |

[ThreadParkTest](jre/src/tomato/test/ThreadParkTest.java) checks permits, interrupts, relative and absolute timeouts, `ReentrantLock` contention, and scheduled thread pools. In ordinary methods, `park` releases the runtime lock. Nested class initialization keeps that lock, so a `park` that would block throws `UnsupportedOperationException`.

A `synchronized native` instance method locks its receiver. A static method locks the declaring class's `Class` object. A thread releases the runtime lock before waiting for the monitor. On return or exception, Tomato releases exactly the level acquired by that call. [SynchronizedNativeTest](jre/src/tomato/test/SynchronizedNativeTest.java) uses two competing threads to check instance monitors, class monitors, and exception handling during reentry.

## Local HTTP server

All four tests require loopback connections. The NIO test also requires a Unix host and the Linux Java 8 class libraries.

- [LoopbackHttpTest](jre/src/tomato/test/LoopbackHttpTest.java) opens a TCP connection on an ephemeral port, sends a request, receives a response, and closes the connection within one interpreter.
- [ThreadSocketTest](jre/src/tomato/test/ThreadSocketTest.java) exchanges data between two Java threads.
- [SocketLifecycleTest](jre/src/tomato/test/SocketLifecycleTest.java) reuses a connection after a read timeout and reads a response after shutting down output.
- [NioSocketTest](jre/src/tomato/test/NioSocketTest.java) checks nonblocking accept, selector wakeup, switching between read and write events, direct buffers, half-close, and deregistration.

```sh
cargo run --locked -- tomato/test/LoopbackHttpTest
cargo run --locked -- tomato/test/NioSocketTest
cargo run --locked -- tomato/test/ThreadSocketTest
cargo run --locked -- tomato/test/SocketLifecycleTest
```

[MyHttpServer2](jre/src/tomato/test/MyHttpServer2.java) serves requests sequentially on a single thread. It returns a page in Chinese and sets `Content-Length` to the number of UTF-8 bytes. Start it below, run `curl -i http://127.0.0.1:8080/` in another terminal, then press Ctrl+C to stop the server.

```sh
cargo run --locked -- tomato/test/MyHttpServer2
```

### Local HTTPS test

The [test script](tests/https/run.py) uses Python 3, OpenSSL, and JDK tools to generate a temporary certificate and start an HTTPS server bound to `127.0.0.1`. Install the [full Java 8 runtime](#using-a-full-java-8-runtime) first. Use a release build because the TLS handshake is computationally expensive.

```sh
cargo build --release --locked
install -m 755 target/release/tomato bin/tomato
python3 tests/https/run.py
```

OpenJDK 17 and Tomato each ran the same [Java client](tests/https/HttpsProbe.java) twice. With a temporary trust store containing the test certificate, both negotiated TLS 1.3 and received HTTP 200 with body `A`. With their default trust stores, both rejected the self-signed certificate. The script leaves the system trust store untouched. This test runs separately from the 25 framework checks.

## Full GC

A dedicated thread performs **stop-the-world mark-and-compact collection** over the entire Java heap. The default heap limit is 4 MiB. Pass a byte count to `-Xmx` or use an integer with a case-insensitive `k`, `m`, or `g` suffix. Heap addresses are 32 bits, so the limit must be below 4 GiB. Rust allocates metaspace, thread stacks, and GC bookkeeping separately.

```sh
cargo run --locked -- -Xmx256k -verbose:gc tomato/test/FullGcThreadTest
```

The JDK allocates thread groups, system properties, class loaders, and other objects during startup. With Corretto 8 libraries, heaps of 64 KiB and 128 KiB ran out of space before `main`. This demo uses 256 KiB. Here is the first GC entry written to standard error in one run. Exact numbers depend on the environment and thread scheduling.

```text
[Full GC #1] 258928 -> 147248 bytes, Xmx=262144, live=2480, thread=tomato-full-gc
```

There were 3,216 bytes free, too little for the next allocation. The collector reclaimed 111,680 bytes and kept 2,480 objects alive. The `thread` field names the thread that performed the collection.

### How a collection works

1. **Trigger collection.** The [allocator](src/runtime/heap.rs) checks capacity only on allocation. If an object exactly fills the heap, the allocator writes its header before requesting GC. If it would exceed the limit, the allocator requests GC first and retries. Java code can also call `System.gc()`. The first request starts `tomato-full-gc`, and later requests reuse it.
2. **Scan the requesting thread and static fields.** While holding the `Vm` lock, the thread [scans](src/memory/gc.rs) its local variables, operand stacks, and static reference fields of loaded classes. It hands the object IDs and heap to the GC thread. Ordinary `getfield` and `new` instructions need no stack walk, and a static field write updates only the class itself.
3. **Pause the other threads.** Threads waiting for the runtime lock, a monitor, or blocking I/O temporarily hand over their stacks. Threads doing local computation check for a pause request at a [safepoint](src/interpreter/instructions/op_code.rs) every 256 bytecodes. Once the GC thread acquires the write lock, it scans those stacks and any outer stacks suspended during `<clinit>`. Handing over a stack moves a Rust `Vec` without copying its frames.
4. **Mark breadth-first.** The [collector](src/memory/gc.rs) enqueues root references. For each object it dequeues, it follows references in instance fields and arrays. It marks objects when they first enter the queue, so cycles never cause repeated traversal.
5. **Compact and resume.** In address order, the collector moves live objects toward the start of the heap, updates `address_map`, keeps object IDs stable, zeroes the freed space, and returns the heap. Execution resumes. An allocation that still cannot fit throws `OutOfMemoryError`. An object larger than the entire heap fails immediately. Tomato reserves an error instance at startup so it can throw even when the heap is full.

### What keeps an object alive?

GC roots include references on thread stacks, static reference fields, live thread objects, monitors, class mirrors, string literals, and temporary references held during native calls and multi-step allocations. A string registered dynamically through `String.intern()` can be collected once it loses its other strong references.

In the first [FullGcThreadTest](jre/src/tomato/test/FullGcThreadTest.java) case, the only reference to an array is a local variable in a waiting thread. The main thread triggers GC through repeated allocation, then wakes the waiting thread. That thread must read the original value and confirm it owns the monitor again. The second case has two threads allocate arrays concurrently and check their results independently. Running this class prints `tomato/test/FullGcThreadTest passed` twice.

[FullGcTest](jre/src/tomato/test/FullGcTest.java) requests collection while preparing a second method argument, during nested static initialization, and at the deepest point of a recursive call. Each case checks objects still in use on the caller's stack.

```sh
# Check inherited fields, cycles, multidimensional arrays, and object identity after compaction
cargo run --locked -- -Xmx256k tomato/test/FullGcTest

# Fill a small heap with live objects, catch OutOfMemoryError, then allocate again
cargo run --locked -- -Xmx256k tomato/test/FullGcRecoveryTest
```

## Running and adding regression tests

[Test.java](jre/src/tomato/test/Test.java) runs the Java cases in sequence. [Result.report](jre/src/tomato/test/Result.java) calls `System.out.println` to print each status, for example `tomato/test/Test99 passed`. These commands list failures and summarize the run.

```sh
mkdir -p target
cargo run --locked -- tomato/test/Test > target/java-tests.log
LC_ALL=C awk '
  /^tomato\/test\/[^ ]+ passed$/ { passed++ }
  /^tomato\/test\/[^ ]+ failed$/ { failed++; print }
  END { printf "%d passed, %d failed\n", passed, failed }
' target/java-tests.log
```

The recorded run produced **1,556 results, 1,556 passed, 0 failed**. A class name can appear many times because one class can report multiple results. **Check both the total and the failure count.** The process can exit with status 0 even if an individual check failed.

- [ComparisonMatrixTest](jre/src/tomato/test/ComparisonMatrixTest.java) reports 328 input pairs.
- [RegexMatrixTest](jre/src/tomato/test/RegexMatrixTest.java) combines 14 patterns with 14 inputs for 196 results.
- [TypeMatrixTest](jre/src/tomato/test/TypeMatrixTest.java) checks 14 values against 14 target types for 196 results.
- [ReflectArrayMatrixTest](jre/src/tomato/test/ReflectArrayMatrixTest.java) combines 16 element types with 25 dimension sets, including zero and negative lengths and elements that are themselves arrays.

[JdkRuntimeTest](jre/src/tomato/test/JdkRuntimeTest.java) covers inherited thread-local variables, two threads calling `ConcurrentHashMap.merge`, `Random.ints`, UTF-16BE encoding, widening conversions in reflective array access, and wrapping constructor exceptions.

[MethodDispatchTest](jre/src/tomato/test/MethodDispatchTest.java) covers cross-package overriding, multilevel inheritance, default interface methods, and access checks. A same-named method in another package cannot directly override a package-private method. If an intermediate class in the original package overrides it as `public`, a subclass in another package can override that method. Run `./bin/tomato tomato/test/MethodDispatchTest` to see this group alone.

[test_reports.py](tests/test_reports.py) checks console output using the built `bin/tomato` and `bin/tomato-tests.jar`. It runs `Test` and the legacy `Test0` entry point, then launches individual tests and checks class names and status line counts. Unexpected standard output from either suite entry point also fails the check. By default it checks 206 standalone entry points. Add `--loopback` for four more tests requiring local ports.

```sh
python3 tests/test_reports.py
```

Run `cargo run --locked -- tomato/test/BigDecimalTest` to check rounding of monetary values and scientific notation. Other standalone tests cover [hash collisions](jre/src/tomato/test/HashMapTest.java), [in-memory streams and EOF exceptions](jre/src/tomato/test/DataStreamTest.java), [shallow copies](jre/src/tomato/test/ObjectCloneTest.java), and [special floating-point values](jre/src/tomato/test/MathSpecialValuesTest.java).

[FileTest](jre/src/tomato/test/FileTest.java) requires write access to the system temporary directory. It creates a file exclusively and deletes it when finished. The regular regression suite opens no listening ports.

### Adding a test

Java code reports each result explicitly. The `ireturn` instruction simply passes back an integer. Returning the same integer from an ordinary method produces no test output. The suite uses `Result.report` for each call. Standalone tests can use `Result.check` to print `failed` before throwing `AssertionError`.

1. Create a class under `jre/src/tomato/test/` and have `test()` return [Result.SUCCESS or Result.FAILED](jre/src/tomato/test/Result.java).
2. Register the call in [Test.java](jre/src/tomato/test/Test.java), for example `report(99, new Test99().test());` or `reportTest("NullArrayAccess", NullArrayAccessTest.test());`. For a standalone entry point, see `Result.check("BigDecimalTest", test());` in [BigDecimalTest.main](jre/src/tomato/test/BigDecimalTest.java).
3. Rebuild the Java code, run the new case on its own, then run the full suite and compare the existing results.

### Rust tests

Rust tests can construct constant pools and frames directly to exercise bytecode that is difficult to express in Java source.

```sh
cargo test --locked
cargo test --locked --release
```

**All 67 Rust tests passed** in the recorded run.

- [Instruction checks](tests/invalid_bytecode.rs) cover empty stacks, native arguments, uninitialized locals, overwritten wide slots, and incomplete switch tables.
- [Class file parsing](src/classloader/class_loader.rs) covers truncating a minimal class at every byte, invalid constant pool indices, and out-of-range exception tables.
- [Array instructions](tests/array_bytecode.rs) cover truncated instructions, bad constant pool indices, insufficient operands, and eight load/store pairs across nine element types.
- [Shared runtime tests](tests/shared_runtime.rs) use two Rust threads to verify independent stacks, shared arrays, and execution of stack-only instructions while the runtime lock is held.
- [Dynamic invocation tests](tests/invokedynamic.rs) cover reserved bytes, truncated bootstrap arguments, and independent caching of linkage errors at each call site.
- Other integration tests cover [field descriptors](tests/field_descriptor.rs), [constant pool index widths](tests/ldc.rs), [operand stack slot widths](tests/operand_stack.rs), and [wide instructions and long jumps](tests/wide.rs).

## Differential testing with OpenJDK

Run [tests/differential.py](tests/differential.py) from the project root with Python 3, Cargo, and a JDK. The reference runs used OpenJDK 17. Install the [matching Java 8 libraries](#using-a-full-java-8-runtime) first. The script prefers `TOMATO_JAVA8_HOME` and falls back to the Java 8 libraries in `bin/lib/`.

```sh
python3 tests/differential.py
```

The script builds Tomato and compiles the Java 8 bytecode once in a temporary directory. OpenJDK uses its own standard library and Tomato uses the project's runtime. Both read test classes from the same JAR. The script compares each output by identifier. Pass `--tomato target/release/tomato` to use an existing binary. Each process has 30 seconds per group by default. Use `--timeout 60` to raise the limit.

| Group | What the script compares | Checks |
| --- | --- | ---: |
| ComparisonMatrixTest | Six relational operators per input pair, including integer boundaries, signed zero, infinity, and NaN | 328 |
| RegexMatrixTest | Full matches after `Matcher.reset` with Unicode, backreferences, line breaks, and empty input | 196 |
| TypeMatrixTest | Casts, `instanceof`, and reflective type checks for interfaces and multidimensional arrays | 196 |
| ReflectArrayMatrixTest | Array class names or exception types, lengths at each level, independent rows, and default values | 400 |
| [ArithmeticProbe](tests/java/ArithmeticProbe.java) | Arithmetic, remainders, bitwise operations, and shifts on `int` and `long` | 220 |
| [RuntimeApiProbe](tests/java/RuntimeApiProbe.java) | Atomic integers, references and arrays, lock reentry, encodings, byte order, CRC32, time zones, currencies, class loaders, resources, constructors, files, directories, RuntimeMXBean, static constants, and checked exceptions | 33 |
| [NetworkProbe](tests/java/NetworkProbe.java) | IPv4, IPv6, localhost, unresolved addresses, library naming, thread groups, socket options, and invalid states | 14 |
| [AnnotationProbe](tests/java/AnnotationProbe.java) | Annotations on classes, methods, parameters, and type uses, plus defaults, proxies, inner classes, and package objects | 12 |
| [NioProbe](tests/java/NioProbe.java) | 400 path combinations, directory permissions, file copies, channel reads and writes, seeking, and truncation | 414 |
| [ZipProbe](tests/java/ZipProbe.java) | Chunked compression and decompression, empty input, compression levels, raw DEFLATE, and exceptions | 31 |
| [JarProbe](tests/launcher/JarProbe.java) | Standalone JAR launch, class loaders, test JAR isolation, manifests, arguments, resources, inner classes, and JarFile reads | 14 |
| InvalidBytecode | `ClassFormatError` or `VerifyError` and exit codes for malformed classes, truncated instructions, bad locals, and invalid native calls | 30 |
| [AccessProbe](tests/launcher/access/AccessProbe.java) | A caller compiled against a library later replaced by a more restrictive version, including field access, calls, reflection, exceptions, and initialization | 22 |
| [OperandProbe](tests/launcher/OperandProbe.java) | Narrow integer truncation, field and method return types, interface argument slots, and missing declarations or implementations | 17 |
| RegressionProbe | Return codes from no-argument static `int` tests called directly in Test.java | 283 |
| WideProbe | Generated methods with more than 255 locals and jumps beyond 32 KiB | 3 |
| [StandardStreamsProbe](tests/java/StandardStreamsProbe.java) | UTF-8 input, object output, standard error, formatting, and unexpected output | 4 |
| [UncaughtProbe](tests/java/UncaughtProbe.java) | Complete uncaught exception traces, including causes and suppressed exceptions | 1 |

These **2,218 checks** overlap with the regression suite. Count them separately. Missing or duplicate output, a timeout, an abnormal exit, or a mismatch makes the script exit with a nonzero status. For example, `cmp/float/4/5` identifies a comparison between elements 4 and 5 in the floating-point input array.

If you have Gson 2.9.0 locally, enable the optional [Gson checks](tests/gson). The script adds Gson classes only to the temporary JAR. Five extra checks cover streaming reads and writes, JSON round trips with private fields, arrays and nested objects, and invalid field values. This brings the total to **2,223 checks**.

```sh
python3 tests/differential.py --gson "$HOME/.m2/repository/com/google/code/gson/gson/2.9.0/gson-2.9.0.jar"
```

## Tested frameworks and libraries

These checks ran on macOS with the Linux Amazon Corretto 8 class libraries on Tomato and OpenJDK 17 as the reference. Spring Boot Web, Spring IoC, and database checks run separately. One script covers the remaining five groups and their 25 checks. Each scenario links to its test code.

| Scenario | Tested versions | Coverage | Passed |
| --- | --- | --- | ---: |
| [Spring Boot Web](tests/frameworks/BootChecks.java) | Spring Boot 2.7.18, Spring MVC 5.3.39, Tomcat 9.0.83 | Three HTTP requests to embedded Tomcat, status codes, response bodies for different parameters, and shutdown. See [packaging and startup limitations](#spring-boot-web). | 4/4 |
| [Spring IoC](tests/spring/SpringProbe.java) | Spring Framework 5.3.39 | Constructor injection, `@Autowired`, `@Configuration`, `@Bean`, singleton and prototype scopes, initialization, and destruction | 13/13 |
| [MySQL JDBC](tests/frameworks/JdbcChecks.java) | MySQL Connector/J 8.3.0 | TLS, Chinese text, prepared statement parameters, monetary values, dates, nulls, SQL error recovery, connection close, batching and transactions in a temporary table | 13/13 |
| [MyBatis](tests/frameworks/ItemMapper.xml) | MyBatis 3.5.16 | Mapper proxies, annotation queries, XML `resultMap`, and both branches of `<choose>` | 3/3 |
| [JSON](tests/frameworks/JsonChecks.java) | Gson 2.9.0, Jackson 2.17.2, Fastjson2 2.0.53, Hutool 5.8.38 | Serialization and deserialization of objects containing Chinese text, newlines, and integer arrays, plus Jackson streaming | 5/5 |
| [HTTP](tests/frameworks/NetChecks.java) | Apache HttpClient 4.5.13, HttpCore 4.4.13, OkHttp 3.14.9, Okio 1.17.5, Hutool 5.8.38 | Local GET requests, response parsing, and Chinese response bodies | 5/5 |
| [Files](tests/frameworks/FileChecks.java) | Apache Commons IO 2.15.0, Okio 1.17.5, Hutool 5.8.38 | UTF-8 reads and writes, file and stream copies, path normalization, and extension extraction | 5/5 |
| [Cryptography and digests](tests/frameworks/CryptoChecks.java) | Bouncy Castle 1.80, Java 8 JCE, Hutool 5.8.38, Apache Commons Codec 1.16.0 | AES-128 encryption and decryption results and SHA-256 digests | 5/5 |
| [Excel](tests/frameworks/ExcelChecks.java) | Apache POI 5.2.5, JExcelAPI 2.6.12, Hutool 5.8.38 | XLS and XLSX reads and writes, Chinese and numeric cells, and parsing the `AA42` address | 5/5 |

OpenJDK also reopened four workbooks written by Tomato and checked sheet names, Chinese text, and numeric values. The HTTP tests connect only to `127.0.0.1`. See the [local HTTPS test](#local-https-test) for TLS handshakes and certificate validation. These results cover only the listed operations. The scripts combine dependencies into a temporary JAR, so a multi-JAR classpath remains untested.

### Rerunning the 25 framework checks

Install the [full Java 8 libraries](#using-a-full-java-8-runtime) first. JCE requires a cryptography provider. Apache HttpClient and OkHttp initialize TLS components even for plain HTTP requests. Run the following commands from the project root.

```sh
cargo build --release --locked --bin tomato

# Fetch missing dependencies from Maven Central on the first run
python3 tests/frameworks/run.py --tomato target/release/tomato --download

# Rerun selected groups offline once dependencies are cached
python3 tests/frameworks/run.py --tomato target/release/tomato --group Json Excel
```

Both processes must exit normally and produce identical standard output line by line. Logs go to `target/framework-results/`. See the [individual results and dependency notes](tests/frameworks/README.md). These 25 checks run separately from `Test.java` and the differential suite. Spring IoC uses the differential command below.

### MySQL JDBC and MyBatis

The [database script](tests/frameworks/jdbc.py) packages the [Java checks](tests/frameworks/JdbcChecks.java), [XML mapper](tests/frameworks/ItemMapper.xml), and dependencies into one temporary JAR. It runs the JAR on OpenJDK and Tomato against a real MySQL instance, validates query results and exceptions, and compares the recorded passes.

Connector/J looks up GB18030 at startup, so the build copies `charsets.jar` from the full Java 8 distribution. The MySQL TLS handshake in this test also needed elliptic curve support. Point the build at the Bouncy Castle 1.80 `bcprov-jdk18on` JAR. It copies the provider to `bin/lib/ext/` and registers it in Tomato's copy of `bin/lib/security/java.security`. The original JDK and application code stay unchanged. Supply both variables whenever you specify the Java 8 installation again.

```sh
TOMATO_JAVA8_HOME=/path/to/jdk8 \
TOMATO_BCPROV_JAR=/path/to/bcprov-jdk18on-1.80.jar ./build.sh
cargo build --release --locked --bin tomato

export DB_URL='jdbc:mysql://127.0.0.1:3306/demo?useUnicode=true&characterEncoding=UTF-8&serverTimezone=Asia/Shanghai&sslMode=REQUIRED'
export DB_USERNAME=demo
python3 tests/frameworks/jdbc.py --download
```

Replace the example database and username with your own. The script prompts for a password or reads `DB_PASSWORD`. The `--download` option fetches missing JDBC, Protobuf, and MyBatis dependencies. The default run only queries constants and connection state. It runs 13 checks per database, including three MyBatis checks. Set `VIEW_DB_URL` for a second read-only target using the same credentials.

On a dedicated test database, run `python3 tests/frameworks/jdbc.py --transactions` to add three checks for batch inserts, rollback, and commit on `DB_URL`. This brings the total to 16. The account needs permission to create temporary tables. Writes go only to a connection-local InnoDB temporary table. Checks on `VIEW_DB_URL` are always read-only.

MyBatis probes for `Class.isRecord()`, absent in Java 8, via `MethodHandles.lookup().findVirtual`. Tomato can throw `NoSuchMethodException` for such lookups. Creating general callable handles for existing methods is still unsupported. These checks reuse a JDBC connection and do not cover connection pools or Spring integration with MyBatis.

### Spring IoC

Tomato runs both programmatic and annotation-based IoC examples with Spring Framework 5.3.39. [SpringProbe](tests/spring/SpringProbe.java) tests constructor injection and bean lifecycle, then explicitly registers a configuration class to check private field injection and singleton behavior after configuration enhancement.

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

Run these commands from the project root. If you already have all six JARs, pass their directory directly to `--spring`.

```sh
mkdir -p target/spring-5.3.39
for module in core jcl beans aop expression context; do
  jar="spring-$module-5.3.39.jar"
  curl -fsSL "https://repo.maven.apache.org/maven2/org/springframework/spring-$module/5.3.39/$jar" \
    -o "target/spring-5.3.39/$jar"
done
python3 tests/differential.py --spring target/spring-5.3.39
```

The script adds the Spring classes and `META-INF/spring.factories` to a temporary `tomato-tests.jar`, leaving `bin/` untouched. The message `SpringProbe: 13 matched` means all 13 results matched OpenJDK. The total is **2,231 checks** with the default suite or **2,236** when you also pass `--gson`.

The JDK system class loader and generated proxies share the existing class table. Spring uses CGLIB to enhance the default `@Configuration` class. Calling an `@Bean` method directly on the configuration object still returns the container's singleton. These 13 tests cover IoC only. General AOP remains untested. See [Spring Boot Web](#spring-boot-web) for component scanning and web startup. A separate non-web application also read `application.properties` and ran a `CommandLineRunner`.

## Benchmarks

Between `4fd3a095` and `ea518743`, Tomato achieved a **2.23× geometric mean speedup** over ten single-threaded workloads. Array copying improved by 13.33×. Excluding that workload, the geometric mean speedup was **1.83×** over the other nine. Startup is measured separately.

### Tomato and OpenJDK

These results come from one benchmark series on macOS 26.2 (arm64). Tomato used a Rust 1.96.0 release build and Java 8 libraries. OpenJDK 17.0.19 used its own libraries. All modes ran the same Java 8 bytecode with `-Xmx64m` and produced identical results.

Times are **milliseconds per complete workload**. Lower is better. The earlier Tomato numbers come from the initial run. The later Tomato build and both OpenJDK modes were measured together in a follow-up run. Speedup divides the earlier time by the later time using unrounded values. A value below 1 means the newer build took longer.

| Workload | Tomato before | Tomato after | Speedup | OpenJDK `-Xint` | OpenJDK default |
| --- | ---: | ---: | ---: | ---: | ---: |
| 100,000 integer operations | 5.0380 | 4.6752 | 1.08× | 0.4411 | 0.0460 |
| 100,000 static method calls | 38.6127 | 12.6814 | 3.04× | 1.2375 | 0.0460 |
| Recursive `fib(20)` | 6.8742 | 2.4062 | 2.86× | 0.2618 | 0.0086 |
| Sum 65,536 integers | 4.5203 | 4.6508 | 0.97× | 0.2695 | 0.0151 |
| Copy 65,536 integers in 64 batches | 0.3310 | 0.0248 | 13.33× | 0.0144 | 0.0047 |
| Copy, sort, and hash 2,048 integers | 2.6555 | 2.7059 | 0.98× | 0.2639 | 0.0184 |
| Allocate 10,000 objects and read fields | 14.8487 | 5.5806 | 2.66× | 0.3242 | 0.0382 |
| 4,096 `HashMap.get` lookups | 11.8766 | 5.1945 | 2.29× | 0.3519 | 0.0061 |
| Append 500 groups of values with `StringBuilder` | 5.4245 | 2.5190 | 2.15× | 0.2416 | 0.0045 |
| Parse 20 JSON objects with Gson | 4.9950 | 2.5884 | 1.93× | 0.2199 | 0.0073 |
| Start an empty program and exit | 48.8105 | 47.9492 | 1.02× | 23.5318 | 23.5964 |

A second run alternated the two Tomato versions to check for measurement noise. The geometric mean speedup was **2.26×**. Summing an array was still 2.4% slower, while sorting was 0.9% faster. Neither workload showed a consistent speedup.

Why did copying 65,536 integers improve so much while summing them barely changed? After checking types and bounds, [`System.arraycopy`](src/native/native_system.rs) can copy a whole block of primitive data. Summing still executes individual array loads, additions, and loop branches. Static calls and recursion benefit from [method resolution caching and frame buffer reuse](#does-every-call-look-up-a-method-by-name).

Across the same ten workloads, the newer Tomato build took **9.95× as long as OpenJDK in interpreter-only mode** (`-Xint`) and **184.68× as long as OpenJDK in default mode**, using geometric means. The JIT can inline methods and eliminate some computations. These ratios describe the ten workloads in the table and cannot predict web service throughput.

### Reproducing the comparison

Follow the [quick start](#quick-start) to prepare the runtime in `bin/`. Run the [comparison script](tests/benchmark/compare.py) from the project root. It builds the current Tomato version, compiles the benchmark once with `javac --release 8`, and runs it on Tomato and both OpenJDK modes.

```sh
# Measure startup and the nine core workloads
python3 tests/benchmark/compare.py

# Run every workload in the table with a local copy of Gson 2.9.0
python3 tests/benchmark/compare.py --gson "$HOME/.m2/repository/com/google/code/gson/gson/2.9.0/gson-2.9.0.jar"
```

The [core workloads](tests/benchmark/Compare.java) and [Gson workload](tests/benchmark/GsonBench.java) each warm up for at least 350 ms before seven measurement rounds. Each round repeats the complete workload for at least 20 ms and divides elapsed time by the number of completions. Each mode runs in three processes. The script takes the median within each process and then the median of those three medians. The `startup` measurement runs from process creation to exit of an empty main program. The script warms up once and reports the median of nine runs.

The `vs Xint` and `vs JIT` columns divide Tomato's elapsed time by the respective OpenJDK time. Each run overwrites `target/benchmark.csv`. Save a copy before comparing versions.

The older commit `4fd3a095` predates the comparison script. To reproduce the earlier measurements, check it out in a separate directory, copy `tests/benchmark/` from `ea518743` and the same `bin/` runtime into it, then run the commands from that checkout. The script recompiles the Rust source in its working directory.

### Quick per-iteration measurements

```sh
python3 tests/benchmark/run.py
```

The [benchmark script](tests/benchmark/run.py) builds a release binary by default. Use `--tomato bin/tomato` to select an existing one. The [Java benchmark](tests/benchmark/Benchmark.java) measures integer arithmetic, static calls, and object allocation with field reads. Each workload warms up once, then runs five samples of 20,000 iterations. The result is the median in **nanoseconds per iteration**. For more samples, try `--rounds 100000 --samples 7`.

## Current limitations

Tomato is a learning project for experimenting with Java 8 bytecode. You can launch a main class or an application JAR. **Use small, trusted programs.** A malformed class file can still trigger a Rust panic.

### Bytecode and exceptions

- Unbound native methods throw `UnsatisfiedLinkError`. Legacy `jsr` and `ret` subroutines are unsupported.
- The class loader reports `ClassFormatError` if a file ends partway through the constant pool, a method body, or an exception table. The interpreter reports `VerifyError` with the method name and bytecode offset for unknown opcodes, arithmetic on an empty stack, and reads of uninitialized locals. It checks selected instructions at execution time. A complete bytecode verifier is still missing.
- [Stack traces](src/native/native_throwable.rs) include Java frames, source files, and line numbers. Uncaught exceptions go to standard error. Native calls have no separate Java frame.
- Each [interpreter stack](#recovering-from-a-stack-overflow) has a fixed limit of 1,024 Java frames. Nested stacks for class initialization count separately. The `-Xmx` option controls only the Java heap. There is no `-Xss` option yet.

### Threads and class initialization

Tomato supports thread startup, state queries, daemon threads, child thread exceptions, sleep, wait, notification, interrupts, timed joins, synchronized blocks, and synchronized instance and static methods. Thread groups support queries, inheritance, and explicit selection. Managing all threads in a group is incomplete. One runtime lock serializes access to the shared heap and metaspace. The Java Memory Model, thread groups, and `java.util.concurrent` are only partially implemented.

Loading and initialization are separate operations. The runtime lock still serializes initialization. During nested `<clinit>` execution the outer call holds the runtime lock throughout. Calling `wait`, including through a `join` that needs to wait, or competing for another thread's monitor throws `UnsupportedOperationException`. Long sleeps and blocking I/O in static initializers can also stall other threads.

The JDK manages `ThreadLocal` and `InheritableThreadLocal`. [AccessController.doPrivileged](src/native/native_access.rs) supports `PrivilegedAction` and `PrivilegedExceptionAction`. The latter wraps checked exceptions in `PrivilegedActionException`. Security contexts and general JNI dynamic library loading are unsupported.

### Memory, types, and arrays

[Unsafe](src/native/native_unsafe.rs) supports layout queries, reads, writes, and compare-and-swap for `int`, `long`, and reference fields and array elements. The runtime lock provides atomicity. The JDK's `java.nio.Bits` can determine byte order with `allocateMemory`, `putLong`, `getByte`, and `freeMemory`. Off-heap buffers use virtual addresses and have a separate total capacity limit equal to `-Xmx`. They expose no host pointers.

Full GC collects only the Java heap. Classes stay loaded. The stack scanner follows references in slots, so an unused local can keep an object alive until the slot is overwritten or the method returns. Weak references still keep their targets alive. Reference queues support explicit operations only. Finalization is unsupported.

The same [assignability check](src/interpreter/instructions/opcode_instanceof.rs) handles `instanceof`, `checkcast`, reflective type checks, and reference array stores. Querying an unloaded interface only reads its class file. Creating a reference array leaves the element class uninitialized. `Array.newInstance` accepts multiple lengths. Dimensions already present in the element type count toward the 255-dimension limit. [ArrayDescriptorTest](jre/src/tomato/test/ArrayDescriptorTest.java) checks the boundary and verifies that `Class.forName` throws `ClassNotFoundException` for invalid array descriptors.

[`System.arraycopy`](src/native/native_system.rs) checks types and bounds before copying a block between matching one-dimensional primitive arrays. Overlapping copies within an array also work. When copying references between arrays, Tomato checks each element and preserves the prefix already copied if an incompatible element appears.

### Standard library coverage

- [File I/O](src/native/native_io.rs) supports ordinary files, directories, shared descriptors, reading, writing, and appending. The JDK creates standard streams and handles encoding through `Charset`, `StreamDecoder`, and `StreamEncoder`. On Unix, `File` and NIO both use the host's `access` permission checks.
- [NIO networking](src/native/native_channel.rs) supports TCP loopback listeners and server-side channel reads and writes. Java 8's `EPollArrayWrapper` uses the host's `poll` and releases the runtime lock while waiting. Client-side `SocketChannel.connect`, UDP, and scatter/gather I/O are unsupported.
- [Unix NIO](src/native/native_nio.rs) supports local paths, regular file copies, and timestamps. The JDK's `FileChannel` shares descriptors with file streams and supports reading, writing, seeking, appending, and truncation. Windows NIO, file locks, memory mapping, extended attributes, directory watching, and scatter/gather I/O remain unsupported.
- [Compression](src/native/native_zip.rs) covers common DEFLATE streams. [ZipFile](src/native/native_zipfile.rs) supports read-only access. Tests cover UTF-8 names and both stored and compressed entries. The Excel examples use the JDK's `java.awt.Color`. Only headless execution is supported.
- [Sockets](src/native/native_socket.rs) support hostname resolution, TCP connection and read timeouts, common socket options, endpoint queries, and half-close. In ordinary Java methods, resolution, connect, accept, read, and write operations release the runtime lock first. `ServerSocket(int)` still binds only to `127.0.0.1`. Reverse DNS is unsupported. Local HTTPS tests cover both acceptance and rejection of a certificate. Coverage of certificate types, protocols, and cipher suites is incomplete.
- [Reflection](src/native/native_reflect.rs) exposes superclasses, direct interfaces, declared fields, methods, constructors, and declared exceptions. Read-only queries leave the target class uninitialized. [Reflective operations](src/native/native_access.rs) cover field and array access, method calls, constructors, primitive widening, and wrapping target exceptions. Nested class information and signature attributes are available. Annotation parsing and generic reflection are incomplete. [Startup properties](src/native/native_system.rs) set `sun.reflect.inflationThreshold` to `Integer.MAX_VALUE` so the JDK keeps using native reflection entry points without relying on privileged accessors generated by HotSpot.
- [Twenty native `StrictMath` methods](src/native/native_math.rs) use Rust floating-point operations, with special handling for `pow` edge cases and ties-to-even rounding in `IEEEremainder`. Some functions are checked within a tolerance. Bit-for-bit agreement with JDK 8's fdlibm is not guaranteed.
- `Random` and `ConcurrentHashMap` use the Java 8 implementations directly. Tests cover sequential random streams and concurrent counting. Coverage of parallel streams and concurrent collection operations is incomplete.
- Date and time tests cover `Date`, `Instant`, `Duration`, leap days, and time rollovers. `SimpleDateFormat` has been tested with the Unix epoch in `Asia/Shanghai`. The default time zone comes from `TZ` or the `/etc/localtime` symlink, with UTC as a fallback.
- System properties default to UTF-8 and `en_US`. The Java method `System.getenv()` can read environment variables inherited by the Tomato process.

## License and contact

Tomato's source code is licensed under the MIT License. See the respective notices for the Java runtime and third-party code.

Contact the project at <kgagag@163.com>.
