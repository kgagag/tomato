# Tomato

[简体中文](README.md) | English

Tomato is a Java 8 virtual machine I wrote in Rust. It runs bytecode from the unmodified Java 8 standard library and manages its own threads, heap and garbage collector. It interprets bytecode by default. With the [tiered JIT](#running-with-the-jit) enabled, hot methods and loops can switch to machine code at runtime.

**Tomato can start [Spring Boot 2.7.18](#spring-boot-web) and [RuoYi 4.8.4](#ruoyi-support).** In the order demo, services running on Tomato and OpenJDK can read each other's orders, share a Redis cache and invalidate entries. Local tests of the original nested RuoYi JAR cover login and selected admin queries.

[Start two threads](#quick-start) and try the same program with the JIT. For a look at performance, see [what changed when iterating over 4,096 integers](#performance-overview).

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
| Memory | [Watch the GC thread pause all Java workers, mark objects breadth-first, and compact the heap](docs/runtime.en.md#full-gc) |
| Networking | [Open a page served by Java](docs/runtime.en.md#local-http-server) in a browser or with curl |
| Spring Web | [Send a request to embedded Tomcat](#spring-boot-web) from a separate client |
| RuoYi | [Start the RuoYi admin application](#ruoyi-support) and check the login page |
| Spring container | [Test constructor injection, `@Configuration`, `@Bean`, and `@Autowired`](docs/testing.en.md#spring-ioc) |
| Databases | [Exercise TLS, transactions, mapper proxies, XML mappings, and dynamic SQL](docs/testing.en.md#mysql-jdbc-and-mybatis) |
| Libraries | [Check tested versions and features](#tested-frameworks-and-libraries) for Jackson, Fastjson2, OkHttp, Hutool, Apache POI, and more |
| Compatibility | [Compare results with OpenJDK](docs/testing.en.md#differential-testing-with-openjdk) on identical Java 8 bytecode |
| Performance | [Review the 54-case comparison and run the benchmarks](#performance-overview) or see [earlier interpreter results](docs/benchmarks.en.md#benchmarks) |
| Runtime internals | [Follow a field write, method lookup, and class initialization](docs/runtime.en.md#runtime-organization) |
| Tests | [Run the suites with `./test.sh`](docs/testing.en.md#batch-verification) or [add a case](docs/testing.en.md#adding-a-test) |
| JIT | [Enable the JIT](#running-with-the-jit) and see [how it avoids repeated checks in a loop](docs/jit.md#遍历时如何减少重复工作) (in Chinese) |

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

An optional sibling directory named `<jar>.d/` takes precedence on the class path and can override classes and resources. Only use trusted directories. Tomato sets `spring.backgroundpreinitializer.ignore=true` for nested launches to avoid contention on JAR locks during class initialization. This launch path gives the extracted classes and dependencies to the system loader. Boot's own loader and nested URL protocol remain outside this path.

After changing Rust code, use `cargo run --locked -- tomato/test/Test` to compile and run the latest version. After changing Java code, run `./build.sh` again to rebuild `tomato-tests.jar`.

### Running with the JIT

Run the two-thread example again with compilation logging. Both threads call the same synchronized method. The expected result is still `synchronized count=2000`. The `-verbose:jit` flag logs the first execution of each compiled entry to stderr.

```sh
./bin/tomato -Xjit-tiered -verbose:jit tomato/test/ThreadCounterDemo
```

Choose one mode and place the VM options before the main class or `-jar`.

| Option | Execution | Default hotness threshold | Cache entries per thread |
| --- | --- | ---: | ---: |
| No option or `-Xint` | Interpret bytecode. `-Xint` overrides all JIT flags. | — | — |
| `-Xjit` | Compile optimized code directly for execution speed | 1,000 | 1,024 |
| `-Xjit-startup` | Reduce initial compilation cost and keep using baseline code | 1,000 | 4,096 |
| `-Xjit-tiered` | Compile baseline code first, then optimize entries that stay hot | 320 | 4,096 |

[The compiler](src/jit/compiler.rs) maps Java operand stack values to virtual registers. Cranelift generates machine code. A long loop can switch to compiled code mid-execution even if its method runs only once. This is called on-stack replacement (OSR). In [tiered mode](docs/jit.md#分层编译), Java threads translate bytecode and a background thread generates and publishes machine code. Threads can share compiled entries.

Use `-Xjit-threshold=1000` and `-Xjit-cache-entries=2048` to adjust the threshold and cache capacity. CLOCK gives recently reused entries a second chance when the cache fills. `-Xjit-stats` reports compilation and fallbacks at shutdown. `-Xjit-stats=500000` prints [cumulative statistics](docs/jit.md#怎样看-jit-统计) every 500,000 entries into compiled code.

### How iteration works

The [collections benchmark](tests/benchmark/CollectionsBench.java) traverses a `List<Integer>` and returns a checksum that depends on element order.

```java
int hash = 1;
for (int key : list) hash = 31 * hash + key;
return hash;
```

1. **Resolve the call.** The interpreter caches method resolution by constant pool index. The JIT can inline up to two receiver types per call site. When inlining stops, it can call a compiled method directly or resume the caller's machine code after the interpreter returns from a callee.
2. **Avoid repeated work.** [The loop optimizer](src/jit/compiler/loops.rs) starts on the original path. Once it establishes which references and lengths stay unchanged on the selected path, later iterations can reuse them, [combine bounds checks](src/jit/compiler/loops/bounds.rs) and keep some `int` fields of a small, unescaped object in registers. The iterator still lives on the heap. Each element is still loaded and type-checked.
3. **Preserve progress on exceptions.** On a null reference, type change or bounds failure, Tomato writes back completed iterations and retries the current iteration on the original path. [GuardProbe](tests/jit/GuardProbe.java) checks that `items[cursor.index++]` advances the cursor exactly once when a load or cast fails.

This optimization uses instructions and data dependencies to select a path. It skips methods that access `volatile` instance fields. The chosen path must be free of external calls, synchronization and shared writes.

The JIT targets 64-bit AArch64 and x86-64. Local tests ran on macOS arm64. It supports [field and array access](src/jit/compiler/heap.rs), selected [recursive calls](src/jit/compiler/recursion.rs), hot loops during class initialization, normal paths through methods with exception handlers, and synchronized instance methods. The interpreter handles contended monitor acquisition, static synchronized methods and exception dispatch. See the [implementation notes](docs/jit.md) in Chinese.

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

Applications can load plugins through a [custom ClassLoader](src/classloader/loader.rs) or a `URLClassLoader`. Two loaders defining the same binary name have separate types, static fields and initialization states. Delegating to a common parent lets them share interfaces. Run `./test.sh --only classloader` to compare with OpenJDK. Class unloading is still unsupported.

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
./test.sh --only lettuce redisson boot-nested-lettuce --download
```

The script starts both Spring Boot instances with the `redis` profile. The first command uses Jedis. The second runs both standalone client suites and tests a nested Spring Boot JAR with Lettuce. Both Boot configurations use Spring Data Redis 2.7.18. [RedisOrderStore](tests/frameworks/RedisOrderStore.java) uses `StringRedisTemplate` to allocate IDs and `RedisTemplate` to store serializable orders. Each instance runs 13 checks. Another 12 checks verify bidirectional order exchange, shared cache hits and eviction across the two processes. The script shuts down all three services on exit.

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

Choose a launch mode.

```sh
./bin/tomato -Xmx512m -jar ruoyi-admin.jar
./bin/tomato -Xjit -Xmx512m -jar ruoyi-admin.jar
./bin/tomato -Xjit-startup -Xmx512m -jar ruoyi-admin.jar
./bin/tomato -Xjit-tiered -Xmx512m -jar ruoyi-admin.jar
```

Open the [login page](http://127.0.0.1:8090/login) after `若依启动成功` appears in the log. In local tests the demo account signed in with a CAPTCHA and opened the home, user, role and department pages. With “Remember me” enabled, the same account could reopen the home page after the session cookie was removed. Read-only list queries passed for users, roles, departments and menus. These tests cover selected routes.

The [setup script](tests/frameworks/ruoyi.py) leaves the original JAR intact. It creates a directory next to the JAR for the loopback port, log path, in-memory Ehcache settings and a [CAPTCHA controller](tests/frameworks/ruoyi/TomatoCaptchaController.java). The host JDK generates glyphs during setup. Tomato renders the PNG at runtime, while RuoYi and Shiro handle the challenge and validation. The adapter is for local demos. Native AWT drawing remains incomplete.

While the service is running, use `python3 -B tests/frameworks/ruoyi/check.py --port 8090` to check the image format, refreshes and caching without submitting the login form.

### Startup and the first CAPTCHA

[Early measurements of the tiered JIT](docs/jit-redesign.md#第一版实测) used the same RuoYi JAR and a 512 MiB heap limit on macOS arm64. Each column records a single process launch from that experiment.

| Stage | Earlier `-Xjit-startup` | First `-Xjit-tiered` build |
| --- | ---: | ---: |
| Launch to startup confirmation | 51.01 s | 35.85 s |
| Login page request | 1.74 s | 1.25 s |
| First CAPTCHA request | 47.54 s | 27.81 s |
| Total from launch to first CAPTCHA | 100.29 s | 64.91 s |

Why did the first CAPTCHA take so long? In the tiered run, `request.getSession()` alone took 27.75 seconds. Creating the first session triggered Yauaa to load its browser identification rules. Once the process had loaded those rules, the next three CAPTCHA requests in fresh sessions took 30, 17 and 29 ms.

With port 8090 free, run `python3 -B tests/frameworks/ruoyi/startup.py --mode Xjit-tiered`. The [startup script](tests/frameworks/ruoyi/startup.py) launches a new process, times startup, the login page, the first CAPTCHA and a refresh within the same session, then stops that process. Measuring `getSession()` separately requires additional instrumentation.

## Checking a build

Run `./test.sh` from the repository root. It builds the current sources and checks Rust, Java, OpenJDK comparisons, JIT, concurrency, GC and local frameworks. It continues after failures and returns a nonzero exit code if any group fails. Each run has its own reports and logs under `target/test-results/`.

Run `./test.sh --list` to see the [groups and requirements](docs/testing.en.md#batch-verification), or `./test.sh --only netty` to rerun Netty. Database connections, an existing RuoYi service and performance benchmarks are opt-in.

### Reproducing CI

[Tomato CI](.github/workflows/ci.yml) runs formatting and lint checks, Rust tests, the build, Java regression checks, JIT comparisons with OpenJDK, and concurrent heap tests. It also checks that the working tree stays clean. To reproduce the checks locally, start in a clean checkout with Python 3 and the [build tools](#quick-start) installed.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
./build.sh
python3 tests/test_reports.py
python3 tests/unsafe.py
python3 tests/jit.py
python3 tests/concurrency/run.py --tomato bin/tomato --rounds 0
git status --short
```

The local run passed 102 Rust tests and 1,565 checks in the Java `Test` runner. The [reporting script](tests/test_reports.py) also verified 148 checks in `Test0` and 207 standalone programs. These results overlap.

[The JIT suite](tests/jit.py) compares 227 lines of JitProbe output across OpenJDK, the Tomato interpreter and Tomato JIT. [TieredProbe](tests/jit/TieredProbe.java) checks calls between methods, GC, exceptions and cache eviction. [CollectionProbe](tests/jit/CollectionProbe.java) covers virtual dispatch, synchronized calls, resizing and on-stack replacement. The separate [differential suite](docs/testing.en.md#differential-testing-with-openjdk) compares 2,374 results with OpenJDK and needs the full Java 8 libraries.

## Tested frameworks and libraries

These checks ran on macOS with the Linux Amazon Corretto 8 class libraries on Tomato and OpenJDK 17 as the reference. Spring Boot Web, Spring IoC, MySQL, Netty and Redis checks run separately. One script covers the remaining five groups and their 25 checks. Each scenario links to its test code.

| Scenario | Tested versions | Coverage | Passed |
| --- | --- | --- | ---: |
| [Spring Boot Web](tests/frameworks/BootChecks.java) | Spring Boot 2.7.18, Spring MVC 5.3.39, Tomcat 9.0.83, Jackson 2.17.2 | HTTP, JSON orders, error handling, caching and shutdown. See [how to run](#spring-boot-web). | 13/13 per VM |
| [Spring Boot with Redis](tests/frameworks/RedisOrderStore.java) | Spring Data Redis 2.7.18 with Jedis 3.9.0 or Lettuce 6.3.2.RELEASE | Both instances run the web checks and share serialized orders and cached results. | 38/38 per configuration |
| [Spring IoC](tests/spring/SpringProbe.java) | Spring Framework 5.3.39 | Constructor injection, `@Autowired`, `@Configuration`, `@Bean`, singleton and prototype scopes, initialization, and destruction | 13/13 |
| [MySQL JDBC](tests/frameworks/JdbcChecks.java) | MySQL Connector/J 8.3.0 | TLS, Chinese text, prepared statement parameters, monetary values, dates, nulls, SQL error recovery, connection close, batching and transactions in a temporary table | 13/13 |
| [MyBatis](tests/frameworks/ItemMapper.xml) | MyBatis 3.5.16 | Mapper proxies, annotation queries, XML `resultMap`, and both branches of `<choose>` | 3/3 |
| [Netty](tests/frameworks/NettyChecks.java) | Netty 4.1.109.Final | Buffers, codecs, scheduling, multiple connections, client and server echo | 9/9 per mode |
| [Lettuce](tests/frameworks/LettuceChecks.java) | Lettuce 6.3.2.RELEASE | Strings, hashes, transactions, async commands and reactive reads | 8/8 per mode |
| [Redisson](tests/frameworks/RedissonChecks.java) | Redisson 3.27.2 | Default codec, maps, atomic counters, lock reentry and contention | 9/9 per mode |
| [Redis](docs/testing.en.md#redis-and-jedis) | Jedis 3.9.0, Redis 8.8.0 | Strings, expiration, hashes, transactions, WATCH, pooling, reconnection and Java object exchange | 16/16 |
| [JSON](tests/frameworks/JsonChecks.java) | Gson 2.9.0, Jackson 2.17.2, Fastjson2 2.0.53, Hutool 5.8.38 | Serialization and deserialization of objects containing Chinese text, newlines, and integer arrays, plus Jackson streaming | 5/5 |
| [HTTP](tests/frameworks/NetChecks.java) | Apache HttpClient 4.5.13, HttpCore 4.4.13, OkHttp 3.14.9, Okio 1.17.5, Hutool 5.8.38 | Local GET requests, response parsing, and Chinese response bodies | 5/5 |
| [Files](tests/frameworks/FileChecks.java) | Apache Commons IO 2.15.0, Okio 1.17.5, Hutool 5.8.38 | UTF-8 reads and writes, file and stream copies, path normalization, and extension extraction | 5/5 |
| [Cryptography and digests](tests/frameworks/CryptoChecks.java) | Bouncy Castle 1.80, Java 8 JCE, Hutool 5.8.38, Apache Commons Codec 1.16.0 | AES-128 encryption and decryption results and SHA-256 digests | 5/5 |
| [Excel](tests/frameworks/ExcelChecks.java) | Apache POI 5.2.5, JExcelAPI 2.6.12, Hutool 5.8.38 | XLS and XLSX reads and writes, Chinese and numeric cells, and parsing the `AA42` address | 5/5 |

OpenJDK also reopened four workbooks written by Tomato and checked sheet names, Chinese text, and numeric values. The HTTP tests connect only to `127.0.0.1`. See the [local HTTPS test](docs/runtime.en.md#local-https-test) for TLS handshakes and certificate validation. These results cover only the listed operations. The scripts combine dependencies into a temporary JAR, so a multi-JAR classpath remains untested.

[Run the 25 checks](docs/testing.en.md#rerunning-the-25-framework-checks) · [MySQL JDBC and MyBatis](docs/testing.en.md#mysql-jdbc-and-mybatis) · [Spring IoC](docs/testing.en.md#spring-ioc)

## Performance overview

**Iterating over 4,096 preboxed integers in an `ArrayList` took 8.59 µs per batch, down from 32.11 µs. OpenJDK took 2.98 µs.** The [loop optimization](#how-iteration-works) cut iteration time by 73.2%. Random reads took 32.0% less time and appends took 5.3% less.

Across 54 equally weighted cases, the geometric mean of Tomato time divided by OpenJDK time fell from **10.36× to 9.96×**, a 3.88% reduction. Excluding the three `ArrayList` cases, the reduction was 0.73% across the other 51. These are single-threaded results after warmup. [Startup and request latency](#startup-and-the-first-captcha) are measured separately.

The table shows 16 cases in **microseconds per batch**. Lower is better. Before and After refer to two saved release binaries built just before and after the loop optimization. Both used `-Xjit-tiered` without PGO. The last column divides the updated Tomato time by OpenJDK time.

| Work per batch | Before | After | OpenJDK 17 | After / JDK |
|---|---:|---:|---:|---:|
| `ArrayList` iteration | 32.11 | 8.59 | 2.98 | 2.88× |
| `ArrayList.get`, shuffled indices | 30.86 | 20.99 | 3.03 | 6.94× |
| `ArrayList.add` with growth | 47.65 | 45.11 | 5.28 | 8.54× |
| `HashMap.put`, 4,096 integer keys | 242.42 | 232.62 | 27.92 | 8.33× |
| 100,000 arithmetic steps | 97.16 | 97.96 | 49.05 | 2.00× |
| 100,000 static calls | 98.02 | 97.01 | 48.80 | 1.99× |
| Recursive `fib(20)` | 41.48 | 41.47 | 8.82 | 4.70× |
| Sum 65,536 integers | 35.17 | 35.40 | 15.69 | 2.26× |
| Copy 65,536 integers in 64 chunks | 14.85 | 15.07 | 4.78 | 3.15× |
| Copy, sort and hash 2,048 integers | 74.96 | 74.39 | 18.71 | 3.98× |
| Allocate 10,000 objects and read fields | 226.04 | 220.96 | 39.08 | 5.65× |
| Append 500 records with `StringBuilder` and hash the result | 59.72 | 58.67 | 4.63 | 12.67× |
| Parse 20 JSON objects with Gson | 88.73 | 86.92 | 7.75 | 11.21× |
| 4,096 `HashMap.get` calls with 1,024 string keys | 112.89 | 128.62 | 6.18 | 20.80× |
| `HashMap.get`, 4,096 distinct string keys | 105.48 | 101.61 | 8.39 | 12.12× |
| Custom linked lookup `find4096` | 39.45 | 51.29 | 4.00 | 12.84× |

**Two results to watch.** The [custom linked lookup](tests/jit/GenericProbe.java) `find4096` took 30.0% longer and remained 29.2% slower in a repeat run. Repeated `HashMap` lookups over 1,024 string keys took 13.9% longer initially and 1.9% less time on a repeat, so the direction of that change is uncertain.

### Running the benchmarks

The comparison ran the same Java 8 bytecode on macOS arm64 with a 64 MiB heap limit. Tomato used the Java 8 class library. OpenJDK 17.0.19 used its own class library and default execution mode. Launch order rotated across three processes per runtime for each case. In each process the [benchmark](tests/benchmark/Compare.java) warmed up for 350 ms and took the median of seven samples. The table reports the median of those three process medians. Checksums matched across all 54 cases.

For `ArrayList` alone, run `python3 -B tests/benchmark/compare.py --tiered --collections ArrayList`. To run all 54 cases, supply a local Gson 2.9.0 JAR and run the five groups below. Omit `--gson` and its path in the first command to skip the JSON test.

```sh
python3 -B tests/benchmark/compare.py --tiered --gson "$HOME/.m2/repository/com/google/code/gson/gson/2.9.0/gson-2.9.0.jar"
python3 -B tests/benchmark/compare.py --tiered --hashmap
python3 -B tests/benchmark/compare.py --tiered --access
python3 -B tests/benchmark/compare.py --tiered --generic
python3 -B tests/benchmark/compare.py --tiered --collections
```

- The 10 [general cases](tests/benchmark/Compare.java) cover arithmetic, calls, recursion, arrays, objects, strings, collections and [Gson parsing](tests/benchmark/GsonBench.java).
- The [string-key HashMap suite](tests/benchmark/HashMapBench.java) measures 4,096 lookups, inserts with default or preset capacity, and replacements in separate batches. Keys have cached hashes and values are preboxed. Timing includes initial bucket allocation. Readback checks follow the timed section.
- The [access benchmark](tests/benchmark/AccessCost.java) compares locals, fields, getters and array reads. [Custom classes](tests/benchmark/GenericBench.java) exercise linked lookups, buffer writes and interface calls.
- The [collections suite](tests/benchmark/CollectionsBench.java) covers 33 operations on 14 implementations. Each runs in a separate JVM with 4,096 preboxed integers. Inserts include resizing, half the set queries hit, and each queue batch includes 4,096 enqueues and 4,096 dequeues.

The [comparison script](tests/benchmark/compare.py) builds the current release binary by default. Compare the `TieredJIT` and `OpenJDK` columns. Multiply the reported milliseconds by 1,000 for microseconds. Raw samples go to `target/benchmark*-tiered.csv`. To compare builds, run each saved binary with `--tomato` and copy the CSV files after each run to avoid overwriting them. See [earlier benchmarks](docs/benchmarks.en.md#benchmarks) for interpreter results.

## Current limitations

Tomato is a learning project for experimenting with Java 8 bytecode. You can launch a main class or an application JAR. **Use small, trusted programs.** A malformed class file can still trigger a Rust panic.

### Bytecode and exceptions

- Unbound native methods throw `UnsatisfiedLinkError`. Legacy `jsr` and `ret` subroutines are unsupported.
- Before publishing a class, the [verifier](src/classloader/verifier/mod.rs) checks every method body, including methods that never run. It validates instruction boundaries, operand and local types, constructor calls, exception handlers and Java 8 `StackMapTable` entries. A malformed class file can raise `ClassFormatError`. Type or control flow errors raise `VerifyError` with the method and bytecode offset.
- Some reference types are unresolved during verification, especially with custom class loaders. Use trusted programs for experiments. The verifier does not provide a security boundary for untrusted classes.
- [Stack traces](src/native/native_throwable.rs) include Java frames, source files, and line numbers. Uncaught exceptions go to standard error. Native calls have no separate Java frame.
- Each [interpreter stack](docs/runtime.en.md#recovering-from-a-stack-overflow) has a fixed limit of 1,024 Java frames. Nested stacks for class initialization count separately. The `-Xmx` option controls only the Java heap. There is no `-Xss` option yet.

### Threads and class initialization

Tomato supports thread startup, state queries, daemon threads, child thread exceptions, sleep, wait, notification, interrupts, timed joins, synchronized blocks, and synchronized instance and static methods. Thread groups support queries, inheritance, and explicit selection. Managing all threads in a group is incomplete. Each Java thread has its own stack, resolution caches and [thread-local allocation buffer (TLAB)](src/runtime/heap.rs) for small objects. Threads can read and write ordinary instance fields and array elements concurrently without taking a global VM lock. Each static field has a separate lock. The Java Memory Model, thread groups, and `java.util.concurrent` are only partially implemented.

Each class tracks its initialization state. The initializing thread can access the class recursively. Other threads that need the same class initialized wait for the result. Unrelated classes can initialize concurrently. Full GC still pauses all Java workers. See the [runtime guide](docs/runtime.en.md#runtime-organization) and [concurrency tests](tests/concurrency/ConcurrentProbe.java).

The JDK manages `ThreadLocal` and `InheritableThreadLocal`. [AccessController.doPrivileged](src/native/native_access.rs) supports `PrivilegedAction` and `PrivilegedExceptionAction`. The latter wraps checked exceptions in `PrivilegedActionException`. Security contexts and general JNI dynamic library loading are unsupported.

### Memory, types, and arrays

[Unsafe](src/native/native_unsafe.rs) supports field and array access for all eight primitive types and references. Plain reads and writes can span primitive array elements in native byte order, such as reading a `short` from a `byte[]`. CAS supports aligned `int`, `long`, and reference slots. Off-heap buffers use 32-bit virtual addresses, support allocation, resizing, copying and release, and have a separate capacity limit equal to `-Xmx`. The monitor methods share locks with `synchronized`. Java 8's `defineAnonymousClass` remains unsupported. See the [native inventory and Unsafe tests](docs/testing.en.md#native-inventory-and-unsafe-tests).

Full GC collects only the Java heap. Classes stay loaded. The stack scanner follows references in slots, so an unused local can keep an object alive until the slot is overwritten or the method returns. The [collector](docs/runtime.en.md#full-gc) processes weak and phantom references, retains soft references during explicit GC and clears eligible soft references under heap pressure. The Java 8 `ReferenceHandler` enqueues references and runs `Cleaner` callbacks to release unreachable direct buffers. Finalization is unsupported.

The same [assignability check](src/interpreter/instructions/opcode_instanceof.rs) handles `instanceof`, `checkcast`, reflective type checks, and reference array stores. Querying an unloaded interface only reads its class file. Creating a reference array leaves the element class uninitialized. `Array.newInstance` accepts multiple lengths. Dimensions already present in the element type count toward the 255-dimension limit. [ArrayDescriptorTest](jre/src/tomato/test/ArrayDescriptorTest.java) checks the boundary and verifies that `Class.forName` throws `ClassNotFoundException` for invalid array descriptors.

[`System.arraycopy`](src/native/native_system.rs) checks types and bounds and handles overlapping copies within an array. Tomato copies elements directly when the component types match. When copying references between different component types, it checks each element and preserves the prefix already copied if an incompatible element appears.

### Standard library coverage

- [File I/O](src/native/native_io.rs) supports ordinary files, directories, shared descriptors, reading, writing, and appending. The JDK creates standard streams and handles encoding through `Charset`, `StreamDecoder`, and `StreamEncoder`. On Unix, `File` and NIO both use the host's `access` permission checks.
- [NIO networking](src/native/native_channel.rs) supports TCP loopback listeners, blocking and nonblocking client connections, and scatter/gather I/O. Java 8's `EPollArrayWrapper` uses the host's `poll` to wait for events. [Netty tests](tests/frameworks/NettyChecks.java) cover both endpoints in the same VM. UDP channels support unicast, including nonblocking receive and selector events. Multicast and UDP scatter/gather I/O remain unsupported.
- [Unix NIO](src/native/native_nio.rs) supports local paths, regular file copies, and timestamps. The JDK's `FileChannel` shares descriptors with file streams and supports scatter/gather I/O, seeking, appending, and truncation. Windows NIO, file locks, memory mapping, extended attributes, and directory watching remain unsupported.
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
