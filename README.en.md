# Tomato

[简体中文](README.md) | English

Tomato is a Java 8 virtual machine I wrote in Rust. It reads bytecode from `.class` files, interprets one instruction at a time, and manages its own Java heap, threads, and garbage collector.

**Tomato runs a [Spring Boot 2.7.18 web application](#spring-boot-web).** Embedded Tomcat listens on a local port, Spring MVC routes `GET /hello?name=Tomato` to a controller, and the client gets HTTP 200 with the body `Hello Tomato`. The demo bundles the application and its dependencies in a single flat JAR. Boot's nested JAR format is still unsupported.

For a smaller example, [start two threads](#quick-start) or limit the heap to 256 KiB and [watch a Full GC](docs/runtime.en.md#full-gc).

## Why write my own JVM?

**I wanted to do well in interviews and land a job.**

I'm a Java developer. I tried writing my first JVM in C while I was still figuring out pointers. Managing memory myself was more than I could handle, and the whole thing crashed.

I started over in Rust. My first Rust version used a `HashMap` to simulate the heap. It was slow, so I switched to a contiguous block of memory and started calculating field offsets and tracking object addresses myself.

If an interviewer asks me “What happens when the JVM executes `new`?”, I want to be able to walk through my own code and show when the class gets initialized, how the VM allocates the object, and how the reference ends up on the operand stack.

## Where to start

| Topic | What to try |
| --- | --- |
| Bytecode and exceptions | [Follow `1 / 0` into a `catch` block](docs/runtime.en.md#tracing-an-exception) |
| Recursion | [Recover from a stack overflow](docs/runtime.en.md#recovering-from-a-stack-overflow) and see when frames and locks are released |
| Lambdas and method references | [Trace a lambda call](docs/runtime.en.md#tracing-a-lambda-call) to see how `invokedynamic` captures a variable |
| Threads | [Run the threading examples](docs/runtime.en.md#threading-examples) to see OS threads execute Java code and compete for monitors |
| Memory | [Watch the GC thread pause the interpreter, mark objects breadth-first, and compact the heap](docs/runtime.en.md#full-gc) |
| Networking | [Open a page served by Java](docs/runtime.en.md#local-http-server) in a browser or with curl |
| Spring Web | [Send a request to embedded Tomcat](#spring-boot-web) from a separate client |
| RuoYi | [Start the RuoYi admin application](#ruoyi-support) and check the login page |
| Spring container | [Test constructor injection, `@Configuration`, `@Bean`, and `@Autowired`](docs/testing.en.md#spring-ioc) |
| Databases | [Exercise TLS, transactions, mapper proxies, XML mappings, and dynamic SQL](docs/testing.en.md#mysql-jdbc-and-mybatis) |
| Libraries | [Check tested versions and features](#tested-frameworks-and-libraries) for Jackson, Fastjson2, OkHttp, Hutool, Apache POI, and more |
| Compatibility | [Compare results with OpenJDK](docs/testing.en.md#differential-testing-with-openjdk) on identical Java 8 bytecode |
| Performance | [Compare two Tomato builds with OpenJDK](docs/benchmarks.en.md#benchmarks) in interpreted and default modes |
| Runtime internals | [Follow a field write, method lookup, and class initialization](docs/runtime.en.md#runtime-organization) |
| Tests | [Run the regression suite or add a case](docs/testing.en.md#running-and-adding-regression-tests) |
| Future work | [Read the JIT proposal](docs/jit-plan.md) (in Chinese). No JIT is implemented yet. |

## Quick start

Install rustup, JDK 17, and Maven. [rust-toolchain.toml](rust-toolchain.toml) selects Rust 1.96.0 with rustfmt and Clippy. The repository includes a Java 8 [rt.jar](jre/lib/rt.jar), so you can compile the examples to Java 8 bytecode with JDK 17. These commands have been tested on macOS with OpenJDK 17.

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

## Checking a build

[Tomato CI](.github/workflows/ci.yml) runs formatting and lint checks, Rust tests, the build, and Java regression checks. It also checks that the working tree stays clean. To reproduce the checks locally, start in a clean checkout with Python 3 and the [build tools](#quick-start) installed.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
./build.sh
python3 tests/test_reports.py
git status --short
```

The reference run passed 67 Rust tests and 1,556 Java checks. The reporting script also checks the legacy entry point and 206 standalone programs. Those results overlap. See [regression tests](docs/testing.en.md#running-and-adding-regression-tests) for details.

The [differential suite](docs/testing.en.md#differential-testing-with-openjdk) compares 2,218 results with OpenJDK, or 2,236 with Gson and Spring IoC enabled. This separate suite needs the full Java 8 libraries.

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

OpenJDK also reopened four workbooks written by Tomato and checked sheet names, Chinese text, and numeric values. The HTTP tests connect only to `127.0.0.1`. See the [local HTTPS test](docs/runtime.en.md#local-https-test) for TLS handshakes and certificate validation. These results cover only the listed operations. The scripts combine dependencies into a temporary JAR, so a multi-JAR classpath remains untested.

[Run the 25 checks](docs/testing.en.md#rerunning-the-25-framework-checks) · [MySQL JDBC and MyBatis](docs/testing.en.md#mysql-jdbc-and-mybatis) · [Spring IoC](docs/testing.en.md#spring-ioc)

## Performance overview

Between `4fd3a095` and `ea518743`, Tomato achieved a **2.23× geometric mean speedup** over ten single-threaded workloads. Array copying improved by 13.33×. Excluding that workload, the geometric mean speedup was **1.83×** over the other nine. Startup is measured separately.

[See the workload timings, OpenJDK comparison, and reproduction steps](docs/benchmarks.en.md#benchmarks).

## Current limitations

Tomato is a learning project for experimenting with Java 8 bytecode. You can launch a main class or an application JAR. **Use small, trusted programs.** A malformed class file can still trigger a Rust panic.

### Bytecode and exceptions

- Unbound native methods throw `UnsatisfiedLinkError`. Legacy `jsr` and `ret` subroutines are unsupported.
- The class loader reports `ClassFormatError` if a file ends partway through the constant pool, a method body, or an exception table. The interpreter reports `VerifyError` with the method name and bytecode offset for unknown opcodes, arithmetic on an empty stack, and reads of uninitialized locals. It checks selected instructions at execution time. A complete bytecode verifier is still missing.
- [Stack traces](src/native/native_throwable.rs) include Java frames, source files, and line numbers. Uncaught exceptions go to standard error. Native calls have no separate Java frame.
- Each [interpreter stack](docs/runtime.en.md#recovering-from-a-stack-overflow) has a fixed limit of 1,024 Java frames. Nested stacks for class initialization count separately. The `-Xmx` option controls only the Java heap. There is no `-Xss` option yet.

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

Tomato's source code is licensed under the [MIT License](LICENSE). See the respective notices for the Java runtime and third-party code.

Contact the project at <kgagag@163.com>.
