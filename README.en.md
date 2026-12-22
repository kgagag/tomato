# Tomato

[简体中文](README.md) | English

Tomato is a Java 8 virtual machine I wrote in Rust. It interprets Java bytecode by default and can compile hot methods and loops to machine code with `-Xjit`. It manages its own Java heap, threads, and garbage collector.

**Tomato runs a [Spring Boot 2.7.18 web application](#spring-boot-web).** The example accepts JSON orders through Spring MVC. Two instances running on OpenJDK and Tomato can read each other's orders, share a Redis cache and invalidate cached entries. The demo runs as a flat JAR or a Spring Boot 2 nested JAR.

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
| JIT | [Enable the JIT](#running-with-the-jit) and [compare performance](#performance-overview) |

## Quick start

Install rustup, JDK 17, and Maven. [rust-toolchain.toml](rust-toolchain.toml) selects Rust 1.96.0 with rustfmt and Clippy. The repository includes a Java 8 [rt.jar](jre/lib/rt.jar), so you can compile the examples to Java 8 bytecode with JDK 17. These commands have been tested on macOS with OpenJDK 17.

```sh
git clone https://gitee.com/dogqin/tomato.git
cd tomato
./build.sh
./bin/tomato tomato/test/ThreadCounterDemo
```

[ThreadCounterDemo](jre/src/tomato/test/ThreadCounterDemo.java) starts two threads. Each calls a synchronized method 1,000 times on the same instance. The main thread waits for both with `join()`. Look for `synchronized count=2000`.

[build.sh](build.sh) puts the VM, the original Java 8 class library, and a separate test JAR in `bin/`. On macOS you can also double-click [build.command](build.command) in Finder. On Windows, run [build.bat](build.bat) from the project root, then run `bin\tomato.exe tomato/test/ThreadCounterDemo`.

Run `./build.sh --pgo` for a release build with profile-guided optimization. The script runs a [separate Java workload](jre/tools/PgoTraining.java) to collect a profile, then rebuilds Tomato using that profile. Both builds must match OpenJDK’s result before the script installs the optimized binary at `bin/tomato`. Plain `./build.sh` still installs a debug build.

PGO requires `llvm-profdata`. The script checks the Rust toolchain, PATH, and the Xcode command line tools on macOS. If needed, run `rustup component add llvm-tools` or set `LLVM_PROFDATA` to the full path of the tool. To benchmark the installed binary, run `python3 tests/benchmark/compare.py --tomato bin/tomato`.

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

The launcher reads the main section of the manifest, including continuation lines. It exits with status 2 if the JAR path is missing, the file cannot be opened, or the main class declaration cannot be read. Package application classes and dependencies in the same JAR. JDK 8 resource lookup can use the manifest's `Class-Path` to let Spring scan a directory for components.

**Spring Boot 2 nested JARs.** For `org.springframework.boot.loader.JarLauncher`, Tomato reads `Start-Class` and calls the application's `main` directly. The [launcher](src/classloader/boot_jar.rs) extracts `BOOT-INF/classes` and each dependency JAR to a private temporary directory. It follows `BOOT-INF/classpath.idx` when present and archive order otherwise. The original archive and the individual libraries stay intact. A normal exit removes the temporary directory. Forced termination can leave temporary files.

An optional sibling directory named `<jar>.d/` takes precedence on the class path and can override classes and resources. Only use trusted directories. Tomato sets `spring.backgroundpreinitializer.ignore=true` for nested launches to avoid contention on JAR locks during class initialization. This uses Tomato's shared class table without Boot's class loader isolation or nested URL protocol.

After changing Rust code, use `cargo run --locked -- tomato/test/Test` to compile and run the latest version. After changing Java code, run `./build.sh` again to rebuild `tomato-tests.jar`.

### Running with the JIT

Tomato starts in the interpreter. With `-Xjit`, it counts method calls and samples loop back edges. Once a method or loop becomes hot, [the compiler](src/jit/compiler.rs) translates operand stack values into virtual registers. Cranelift generates native code. A long loop can switch to native code while it is running.

```sh
./bin/tomato -Xjit -verbose:jit -Xmx512m -jar app.jar
./bin/tomato -Xint -Xmx512m -jar app.jar
```

Place VM options before the main class or `-jar`. `-verbose:jit` logs the first execution of each compiled entry to stderr. `-Xint` takes precedence over `-Xjit`. The default threshold is `-Xjit-threshold=1000`. Each thread has 1,024 cache slots for methods and loops. Adjust it with `-Xjit-cache-entries=2048`. When full, Tomato uses CLOCK to give reused entries a second chance.

Add `-Xjit-stats` to report compilation rejections, machine code executions and frequent fallback sites on stderr at shutdown. For a long-running service, use `-Xjit -Xjit-stats=500000` to print a cumulative report every 500,000 entries into compiled code. See [JIT statistics](docs/jit.md#怎样看-jit-统计) (in Chinese).

The JIT can inline calls for up to two receiver types, reuse resolved class literals, allocate objects and arrays, and [access fields and arrays directly](src/jit/compiler/heap.rs). If an array index is out of bounds, it restores the Java frames at the failing instruction so the interpreter can throw the exception. Earlier writes are preserved.

The JIT targets 64-bit AArch64 and x86-64. Local tests ran on macOS arm64. The JIT can compile hot loops during class initialization and inside methods with exception handlers. The interpreter still handles exceptions and executes synchronized methods. Threads can compile and run machine code concurrently and reuse compiled entries across threads. See the [implementation notes](docs/jit.md) in Chinese.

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

Tomato executes bytecode from the Java 8 standard library. For example, the JDK checks for repeated calls to `Thread.start()`, manages thread groups, and implements `join()`. When execution reaches a native method such as `start0()`, the interpreter calls [Rust code](src/native/native_thread.rs) to create the OS thread.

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

The build copies JCE, SunJCE, `java.security`, and the cryptography policy files. If the distribution includes JSSE, the build also installs its matching `rt.jar`, `jsse.jar`, `resources.jar`, trust store, time zone data, and currency tables under `bin/lib/`. JSSE depends on internal JDK APIs that vary between releases, so each run uses a single `rt.jar`. Tomato executes the bytecode itself.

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
python3 -B tests/frameworks/boot.py --nested --download
```

[boot.py](tests/frameworks/boot.py) fetches missing dependencies from Maven Central and packages the application, its dependencies, and a merged `META-INF/spring.factories` into one temporary JAR. With `--nested`, the script keeps each library intact and packages the official Boot 2.7.18 launcher. It runs the same JAR on OpenJDK and then on Tomato, each with a 128 MiB heap limit. Omit `--download` once the dependencies are cached.

The default run uses an in-memory store and cache. A Python client sends 12 requests to each instance and checks shutdown. The [order controller](tests/frameworks/OrderController.java) exercises Jackson JSON binding, service injection, path variables and `@RestControllerAdvice`. Two reads of one order should enter the service method only once with `@Cacheable`. After deletion, `@CacheEvict` clears the entry and another read must return 404.

```text
tomato
tomato/test/BootHttpTomato passed
tomato/test/BootHttpSpring passed
tomato/test/BootHttpAgain passed
tomato/test/BootBadJson passed
tomato/test/BootBadQuantity passed
tomato/test/BootCreate passed
tomato/test/BootFind passed
tomato/test/BootFindAgain passed
tomato/test/BootCacheHit passed
tomato/test/BootDelete passed
tomato/test/BootMissing passed
tomato/test/BootCacheEvict passed
tomato/test/BootClose passed
```

### Spring Boot with Redis

Install `redis-server` and run the following command to start an isolated Redis instance on loopback with persistence disabled.

```sh
python3 -B tests/frameworks/boot.py --redis --download
```

The script starts both Spring Boot instances with the `redis` profile. Spring Boot configures Jedis and Spring Data Redis 2.7.18. [RedisOrderStore](tests/frameworks/RedisOrderStore.java) uses `StringRedisTemplate` to allocate IDs and `RedisTemplate` to store serializable orders. Each instance runs 13 checks. Another 12 checks verify bidirectional order exchange, shared cache hits and eviction across the two processes. The script shuts down all three services on exit.

### Trying it in a browser or with curl

The automated check deletes its temporary JAR. To keep a copy for manual testing, run the same packaging code from the project root. Rebuild the JAR after changing the example.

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
curl -i -H 'Content-Type: application/json' -d '{"product":"Tomato","quantity":3}' 'http://127.0.0.1:58933/orders'
curl -i 'http://127.0.0.1:58933/orders/1'
curl -i 'http://127.0.0.1:58933/orders/1'
curl -i 'http://127.0.0.1:58933/orders/reads'
```

On a fresh instance, the first order has ID `1`. After two lookups, the last command should return `{"reads":1}`. Press Enter in the server terminal to stop Tomcat. The message `tomato/test/BootClose passed` confirms that the application context closed.

### How a request reaches the controller

1. Tomcat accepts a connection through `ServerSocketChannel`. [Tomato's NIO implementation](src/native/native_channel.rs) waits for network events with the host's `poll`. Before waiting, the thread publishes its live references for GC. Other Java threads can keep running.
2. Tomcat parses the request and hands it to Spring MVC's `DispatcherServlet`. Spring MVC matches `/hello` and passes the `name` query parameter to `hello()`.
3. Tomato executes the method's bytecode and returns a string. Spring MVC writes it to the response, and Tomcat sends it to the client over the network channel.

**Known limitations.** Two intermittent startup failures have been observed with flat JARs, one involving [lock contention during class initialization](#current-limitations) in `SimpleFormatter` and one involving `ZoneInfoFile`. The latter did not recur in eight cold starts. Its cause is unconfirmed.

## RuoYi support

Tomato has started `RuoYiApplication` from [RuoYi 4.8.4](https://github.com/yangzongzhuan/RuoYi/tree/cb0a9123cb9a95ea0dc2755387b111e34b0ad905) on the `springboot2` branch. Spring initialized Shiro, MyBatis, and Druid and connected to a local MySQL instance. Embedded Tomcat in the original nested JAR served the login form at `GET /login` on port 8090 with HTTP 200.

Three additional checks passed on both Tomato and OpenJDK 17 using identical Java 8 bytecode.

| Method or class | What the test checks |
| --- | --- |
| `SysMenuServiceImpl.getChildPerms()` | Four shuffled menu entries form a three-level tree with the expected sibling order. |
| `SysUser.isAdmin()` | User ID 1 returns `true` and ID 2 returns `false`. |
| `AjaxResult` | Success, warning, and error statuses are correct. A successful response preserves the menu tree in `data`. |

### Run the original executable JAR

Install the [full Java 8 runtime](#using-a-full-java-8-runtime) and build the release binary. For the local demo, build RuoYi with Maven, initialize its database and keep the data source properties in a private file. Run the setup once in the Tomato project root. Skip it if the link and the `ruoyi-admin.jar.d/` directory already exist.

```sh
ln -s ../RuoYi/ruoyi-admin/target/ruoyi-admin.jar ruoyi-admin.jar
python3 -B tests/frameworks/ruoyi.py ruoyi-admin.jar --local-config ../RuoYi/.local/local.properties
```

Choose one of the two launch modes.

```sh
./bin/tomato -Xmx512m -jar ruoyi-admin.jar
./bin/tomato -Xjit -Xmx512m -jar ruoyi-admin.jar
```

Both modes served the login form locally. In a separate JIT run, the demo account signed in with a CAPTCHA and loaded the home page, user, role and department pages. Read-only list queries also passed. These checks cover selected routes.

Open the [login page](http://127.0.0.1:8090/login) after `若依启动成功`. The [setup script](tests/frameworks/ruoyi.py) leaves the original JAR intact. It creates a local directory for the loopback port, log path, in-memory Ehcache settings and a [CAPTCHA controller](tests/frameworks/ruoyi/TomatoCaptchaController.java). The first CAPTCHA can take several minutes while the user agent library initializes. The host JDK generates glyphs during setup. Tomato renders the PNG and Shiro validates the session as usual. This is a local demo with an external rendering adapter. Native AWT drawing remains incomplete.

Run `python3 -B tests/frameworks/ruoyi/check.py --port 8090` to check image format, refreshes and caching without submitting the login form.

## Checking a build

[Tomato CI](.github/workflows/ci.yml) runs formatting and lint checks, Rust tests, the build, Java regression checks, JIT comparisons with OpenJDK, and concurrent heap tests. It also checks that the working tree stays clean. To reproduce the checks locally, start in a clean checkout with Python 3 and the [build tools](#quick-start) installed.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
./build.sh
python3 tests/test_reports.py
python3 tests/jit.py
python3 tests/concurrency/run.py --tomato bin/tomato --rounds 0
git status --short
```

The local run passed 88 Rust tests and 1,565 checks in the Java `Test` runner. The [reporting script](tests/test_reports.py) also checks `Test0` and 207 standalone programs. These results overlap.

[The JIT suite](tests/jit.py) compares 227 lines of JitProbe output across OpenJDK, the Tomato interpreter and Tomato JIT. Additional probes check allocations across GC, array store exceptions, dispatch across receiver types and recompilation after eviction. The separate [differential suite](docs/testing.en.md#differential-testing-with-openjdk) compares 2,307 results with OpenJDK and needs the full Java 8 libraries.

## Tested frameworks and libraries

These checks ran on macOS with the Linux Amazon Corretto 8 class libraries on Tomato and OpenJDK 17 as the reference. Spring Boot Web, Spring IoC, MySQL, and Redis checks run separately. One script covers the remaining five groups and their 25 checks. Each scenario links to its test code.

| Scenario | Tested versions | Coverage | Passed |
| --- | --- | --- | ---: |
| [Spring Boot Web](tests/frameworks/BootChecks.java) | Spring Boot 2.7.18, Spring MVC 5.3.39, Tomcat 9.0.83, Jackson 2.17.2 | HTTP, JSON orders, error handling, caching and shutdown. See [how to run](#spring-boot-web). | 13/13 per VM |
| [Spring Boot with Redis](tests/frameworks/RedisOrderStore.java) | Spring Data Redis 2.7.18, Jedis 3.9.0 | Both instances run the web checks and share serialized orders and cached results. | 38/38 combined |
| [Spring IoC](tests/spring/SpringProbe.java) | Spring Framework 5.3.39 | Constructor injection, `@Autowired`, `@Configuration`, `@Bean`, singleton and prototype scopes, initialization, and destruction | 13/13 |
| [MySQL JDBC](tests/frameworks/JdbcChecks.java) | MySQL Connector/J 8.3.0 | TLS, Chinese text, prepared statement parameters, monetary values, dates, nulls, SQL error recovery, connection close, batching and transactions in a temporary table | 13/13 |
| [MyBatis](tests/frameworks/ItemMapper.xml) | MyBatis 3.5.16 | Mapper proxies, annotation queries, XML `resultMap`, and both branches of `<choose>` | 3/3 |
| [Redis](docs/testing.en.md#redis-and-jedis) | Jedis 3.9.0, Redis 8.8.0 | Strings, expiration, hashes, transactions, WATCH, pooling, reconnection and Java object exchange | 16/16 |
| [JSON](tests/frameworks/JsonChecks.java) | Gson 2.9.0, Jackson 2.17.2, Fastjson2 2.0.53, Hutool 5.8.38 | Serialization and deserialization of objects containing Chinese text, newlines, and integer arrays, plus Jackson streaming | 5/5 |
| [HTTP](tests/frameworks/NetChecks.java) | Apache HttpClient 4.5.13, HttpCore 4.4.13, OkHttp 3.14.9, Okio 1.17.5, Hutool 5.8.38 | Local GET requests, response parsing, and Chinese response bodies | 5/5 |
| [Files](tests/frameworks/FileChecks.java) | Apache Commons IO 2.15.0, Okio 1.17.5, Hutool 5.8.38 | UTF-8 reads and writes, file and stream copies, path normalization, and extension extraction | 5/5 |
| [Cryptography and digests](tests/frameworks/CryptoChecks.java) | Bouncy Castle 1.80, Java 8 JCE, Hutool 5.8.38, Apache Commons Codec 1.16.0 | AES-128 encryption and decryption results and SHA-256 digests | 5/5 |
| [Excel](tests/frameworks/ExcelChecks.java) | Apache POI 5.2.5, JExcelAPI 2.6.12, Hutool 5.8.38 | XLS and XLSX reads and writes, Chinese and numeric cells, and parsing the `AA42` address | 5/5 |

OpenJDK also reopened four workbooks written by Tomato and checked sheet names, Chinese text, and numeric values. The HTTP tests connect only to `127.0.0.1`. See the [local HTTPS test](docs/runtime.en.md#local-https-test) for TLS handshakes and certificate validation. These results cover only the listed operations. The scripts combine dependencies into a temporary JAR, so a multi-JAR classpath remains untested.

[Run the 25 checks](docs/testing.en.md#rerunning-the-25-framework-checks) · [MySQL JDBC and MyBatis](docs/testing.en.md#mysql-jdbc-and-mybatis) · [Spring IoC](docs/testing.en.md#spring-ioc)

## Performance overview

The [benchmark](tests/benchmark/Compare.java) runs the same Java 8 bytecode on macOS arm64 with a 64 MiB Java heap and OpenJDK 17.0.19 as the reference VM. Both Tomato modes use the same PGO build. Times are **microseconds per task** after warm-up. Each value is the median of three process medians, with seven samples per process. Speedup divides Tomato interpreter time by Tomato JIT time.

| Workload | Tomato interpreter | Tomato JIT | OpenJDK default | Tomato speedup |
|---|---:|---:|---:|---:|
| Integer arithmetic | 3,937.65 | 97.08 | 48.04 | 40.56× |
| Static calls | 8,910.97 | 96.14 | 48.29 | 92.69× |
| Recursive Fibonacci | 1,609.73 | 981.55 | 8.93 | 1.64× |
| Array sum | 3,682.29 | 81.25 | 16.27 | 45.32× |
| Array copy | 14.98 | 13.69 | 4.72 | 1.09× |
| Sort | 2,006.18 | 236.01 | 18.70 | 8.50× |
| Object allocation and field reads | 3,877.03 | 3,250.06 | 39.01 | 1.19× |
| HashMap lookups | 3,073.41 | 149.40 | 6.41 | 20.57× |
| StringBuilder appends and hash | 1,295.74 | 132.52 | 4.90 | 9.78× |

For example, the HashMap task performs 4,096 lookups with 1,024 existing string keys. The string task builds 500 records and hashes the result. These timings exclude startup and do not predict web request latency.

```sh
./build.sh --pgo
python3 tests/benchmark/compare.py --tomato bin/tomato --jit
python3 tests/benchmark/compare.py --tomato bin/tomato --jit --access
python3 tests/benchmark/compare.py --tomato bin/tomato --jit --hashmap
```

The [HashMap benchmark](tests/benchmark/HashMapBench.java) runs 4,096 operations per batch with the same pre-hashed String keys and pre-boxed values. It measures reads, inserts with growth, inserts with an initial capacity of 8,192, and replacements on a populated map. The timed loop checks each previous value by identity. Size and contents are checked after timing. See `target/benchmark-hashmap-jit.csv` for raw samples.

The first benchmark writes `target/benchmark-jit.csv`. The second isolates [local, field, getter and array reads](tests/benchmark/AccessCost.java) and writes `target/benchmark-access-jit.csv`. See [earlier interpreter benchmarks](docs/benchmarks.en.md#benchmarks) for the comparison between two older revisions.

## Current limitations

Tomato is a learning project for experimenting with Java 8 bytecode. You can launch a main class or an application JAR. **Use small, trusted programs.** A malformed class file can still trigger a Rust panic.

### Bytecode and exceptions

- Unbound native methods throw `UnsatisfiedLinkError`. Legacy `jsr` and `ret` subroutines are unsupported.
- The class loader reports `ClassFormatError` if a file ends partway through the constant pool, a method body, or an exception table. The interpreter reports `VerifyError` with the method name and bytecode offset for unknown opcodes, arithmetic on an empty stack, and reads of uninitialized locals. It checks selected instructions at execution time. A complete bytecode verifier is still missing.
- [Stack traces](src/native/native_throwable.rs) include Java frames, source files, and line numbers. Uncaught exceptions go to standard error. Native calls have no separate Java frame.
- Each [interpreter stack](docs/runtime.en.md#recovering-from-a-stack-overflow) has a fixed limit of 1,024 Java frames. Nested stacks for class initialization count separately. The `-Xmx` option controls only the Java heap. There is no `-Xss` option yet.

### Threads and class initialization

Tomato supports thread startup, state queries, daemon threads, child thread exceptions, sleep, wait, notification, interrupts, timed joins, synchronized blocks, and synchronized instance and static methods. Thread groups support queries, inheritance, and explicit selection. Managing all threads in a group is incomplete. Each thread has its own stack, allocation buffer and resolution caches. Threads can access instance fields and array elements concurrently. Each static field has a separate lock. The Java Memory Model, thread groups, and `java.util.concurrent` are only partially implemented.

Each class tracks its initialization state. The initializing thread can access the class recursively. Other threads that need the same class initialized wait for the result. Unrelated classes can initialize concurrently. Full GC still pauses all Java workers. See the [runtime guide](docs/runtime.en.md#runtime-organization) and [concurrency tests](tests/concurrency/ConcurrentProbe.java).

The JDK manages `ThreadLocal` and `InheritableThreadLocal`. [AccessController.doPrivileged](src/native/native_access.rs) supports `PrivilegedAction` and `PrivilegedExceptionAction`. The latter wraps checked exceptions in `PrivilegedActionException`. Security contexts and general JNI dynamic library loading are unsupported.

### Memory, types, and arrays

[Unsafe](src/native/native_unsafe.rs) supports layout queries, reads, writes, and compare-and-swap for `int`, `long`, and reference fields and array elements. CAS operates directly on aligned 32-bit and 64-bit values. The JDK's `java.nio.Bits` can determine byte order with `allocateMemory`, `putLong`, `getByte`, and `freeMemory`. Off-heap buffers use virtual addresses and have a separate total capacity limit equal to `-Xmx`. They expose no host pointers.

Full GC collects only the Java heap. Classes stay loaded. The stack scanner follows references in slots, so an unused local can keep an object alive until the slot is overwritten or the method returns. Weak references still keep their targets alive. Reference queues support explicit operations only. Finalization is unsupported.

The same [assignability check](src/interpreter/instructions/opcode_instanceof.rs) handles `instanceof`, `checkcast`, reflective type checks, and reference array stores. Querying an unloaded interface only reads its class file. Creating a reference array leaves the element class uninitialized. `Array.newInstance` accepts multiple lengths. Dimensions already present in the element type count toward the 255-dimension limit. [ArrayDescriptorTest](jre/src/tomato/test/ArrayDescriptorTest.java) checks the boundary and verifies that `Class.forName` throws `ClassNotFoundException` for invalid array descriptors.

[`System.arraycopy`](src/native/native_system.rs) checks types and bounds before copying a block between matching one-dimensional primitive arrays. Overlapping copies within an array also work. When copying references between arrays, Tomato checks each element and preserves the prefix already copied if an incompatible element appears.

### Standard library coverage

- [File I/O](src/native/native_io.rs) supports ordinary files, directories, shared descriptors, reading, writing, and appending. The JDK creates standard streams and handles encoding through `Charset`, `StreamDecoder`, and `StreamEncoder`. On Unix, `File` and NIO both use the host's `access` permission checks.
- [NIO networking](src/native/native_channel.rs) supports TCP loopback listeners and server-side channel reads and writes. Java 8's `EPollArrayWrapper` uses the host's `poll` to wait for events. Client-side `SocketChannel.connect`, UDP, and scatter/gather I/O are unsupported.
- [Unix NIO](src/native/native_nio.rs) supports local paths, regular file copies, and timestamps. The JDK's `FileChannel` shares descriptors with file streams and supports reading, writing, seeking, appending, and truncation. Windows NIO, file locks, memory mapping, extended attributes, directory watching, and scatter/gather I/O remain unsupported.
- [Compression](src/native/native_zip.rs) covers common DEFLATE streams. [ZipFile](src/native/native_zipfile.rs) supports read-only access. Tests cover UTF-8 names and both stored and compressed entries. The Excel examples use the JDK's `java.awt.Color`. Only headless execution is supported.
- [Sockets](src/native/native_socket.rs) support hostname resolution, TCP connection and read timeouts, common socket options, endpoint queries, and half-close. Threads publish live references for GC before blocking on resolution, connect, accept, read or write. `ServerSocket(int)` still binds only to `127.0.0.1`. Reverse DNS is unsupported. Local HTTPS tests cover both acceptance and rejection of a certificate. Coverage of certificate types, protocols, and cipher suites is incomplete.
- [Reflection](src/native/native_reflect.rs) exposes superclasses, direct interfaces, declared fields, methods, constructors, and declared exceptions. Read-only queries leave the target class uninitialized. [Reflective operations](src/native/native_access.rs) cover field and array access, method calls, constructors, primitive widening, and wrapping target exceptions. Nested class information and signature attributes are available. Annotation parsing and generic reflection are incomplete. [Startup properties](src/native/native_system.rs) set `sun.reflect.inflationThreshold` to `Integer.MAX_VALUE` so the JDK keeps using native reflection entry points without relying on privileged accessors generated by HotSpot.
- [Twenty native `StrictMath` methods](src/native/native_math.rs) use Rust floating-point operations, with special handling for `pow` edge cases and ties-to-even rounding in `IEEEremainder`. Some functions are checked within a tolerance. Bit-for-bit agreement with JDK 8's fdlibm is not guaranteed.
- `Random` and `ConcurrentHashMap` use the Java 8 implementations directly. Tests cover sequential random streams and concurrent counting. Coverage of parallel streams and concurrent collection operations is incomplete.
- Date and time tests cover `Date`, `Instant`, `Duration`, leap days, and time rollovers. `SimpleDateFormat` has been tested with the Unix epoch in `Asia/Shanghai`. The default time zone comes from `TZ` or the `/etc/localtime` symlink, with UTC as a fallback.
- System properties default to UTF-8 and `en_US`. The Java method `System.getenv()` can read environment variables inherited by the Tomato process.

## License and contact

Tomato's source code is licensed under the [MIT License](LICENSE). See the respective notices for the Java runtime and third-party code.

Contact the project at <kgagag@163.com>.
