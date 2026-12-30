# Testing Tomato

[Tomato](../README.en.md) · [简体中文](testing.md) | English

[Batch verification](#batch-verification) · [Local results](#local-regression-results) · [CI](#reproducing-ci) · [Add a test](#adding-a-test) · [Compare with OpenJDK](#differential-testing-with-openjdk) · [Frameworks](#framework-checks)

The full suite checks generated machine code. CI is configured for Linux ARM64, Linux x86-64 and Windows x64. See [build targets and validation](usage.en.md#build).

## Batch verification

Install the [build tools](../README.en.md#quick-start) and Python 3.8 or later. From the repository root, run

```sh
./test.sh
```

The [runner](../tests/run_all.py) builds the current sources into `target/release/tomato`, refreshes the Java test JAR and runtime data, and preserves the installed `bin/tomato`. If a build fails, dependent checks skip to avoid testing an old executable.

| Default groups | What they cover |
|---|---|
| `fmt`, `clippy`, `rust`, `rust-release` | Formatting, lints and Rust tests in both debug and release builds |
| `java` | `Test`, `Test0`, standalone programs and six loopback cases |
| `diff` | OpenJDK comparisons, including Gson and Spring IoC when available |
| `classloader` | Custom loader delegation, isolated definitions and JAR loading |
| `threads`, `concurrency`, `jit` | Thread demos, Full GC with 1 to 8 threads, compiled execution and fallback |
| `concurrent-gc` | Exercise split allocations, concurrent graph transfers, small heaps, reference queues and direct buffers in all three execution modes |
| `unsafe`, `fastjson` | Unsafe behavior, Fastjson2 2.0.53 and the version inside the local RuoYi JAR |
| `https` | Trusted and untrusted temporary certificates, using OpenSSL and keytool |
| `json`, `file`, `crypto`, `excel`, `net` | [25 framework checks](../tests/frameworks/README.md) split into five independent groups |
| `netty`, `redis`, `lettuce`, `redisson` | TCP endpoints, codecs, Jedis interoperability and Netty-based Redis clients |
| `boot`, `boot-nested`, `boot-redis`, `boot-nested-redis`, `boot-nested-lettuce` | Flat and nested Spring Boot JARs using local caching or a disposable Redis instance |

Network tests require loopback ports. Full coverage requires [the Java 8 libraries](usage.en.md#using-a-full-java-8-runtime), a local `redis-server` executable and framework JARs. The runner uses cached framework JARs by default. Add `--download` to fetch missing ones. The Fastjson2 check only extracts a dependency from the RuoYi JAR.

```sh
./test.sh --list
./test.sh --only java diff jit
./test.sh --only netty --tomato bin/tomato
./test.sh --download
```

`--tomato` reuses the supplied executable and installed Java test JARs. The following groups are opt-in.

| Command | Additional checks |
|---|---|
| `./test.sh --jdbc` | [Read-only JDBC and MyBatis](#mysql-jdbc-and-mybatis) using environment variables |
| `./test.sh --only jdbc-transactions` | Writes, commit and rollback in a session-local temporary table on a dedicated test database |
| `./test.sh --ruoyi-port 8090` | Check CAPTCHA responses from an existing local RuoYi instance without logging in |
| `./test.sh --only ruoyi-startup --ruoyi-port 8091` | Start RuoYi with local configuration on a free port, time the login page and CAPTCHA, then stop the process |
| `./test.sh --bench` | Basic, heap access and concurrent benchmarks plus [five comparison groups](benchmarks.en.md#performance-overview) |

To benchmark specific workloads, select groups by name. For example, `./test.sh --only bench-hashmap bench-collections` compares HashMap and other collections. Run `./test.sh --only bench-heap` to verify heap layouts and reuse, then compare two write strategies across three Rust test processes. See the [experiment notes](runtime-hardening.md) (in Chinese). The other groups are `bench-basic` (simple timings), `bench-concurrency` (throughput), `bench` (classic workloads and optional Gson), `bench-access` (access costs) and `bench-generic` (user-defined classes).

Each run creates a directory under `target/test-results/`. Open `summary.md` for links to individual logs or read `summary.json` from a script. Counts represent groups, including build steps. Some groups exercise the same Java cases.

Failures allow subsequent groups to run and produce exit code 1 at the end. Missing prerequisites appear as `SKIP`. A skipped group requested with `--only` or `--jdbc` also produces exit code 1. Disabled groups are listed separately.

Run `./test.sh --only classloader` to compare OpenJDK with the interpreter and both JIT modes. The [runner](../tests/classloader/run.py) compiles Java 8 bytecode and keeps the plugin off the application class path. The [eight groups](../tests/classloader/LoaderProbe.java) cover parent-first and child-first delegation, reflection and static state, linkage constraints, failed initialization, six concurrent callers, arrays, direct buffers and `URLClassLoader`. The runner also checks for Full GC and compiled execution of all three definitions of the same method.

Run `./test.sh --only netty` to exercise [Netty 4.1.109.Final](../tests/frameworks/NettyChecks.java) on OpenJDK and all three Tomato modes. The nine cases include client and server checks against plain sockets, multiple connections and a `duplex` test that runs both Netty endpoints in the same VM and verifies a UTF-8 echo across two buffers.

### Local regression results

All 28 groups passed locally with `./test.sh --tomato target/release/tomato` using an existing release build. The table combines that run and subsequent focused checks. The groups overlap, so count them separately.

| Rerun | Local results and coverage |
| --- | --- |
| `./test.sh --only rust rust-release` | 139 Rust tests passed in each of the debug and release builds |
| `./test.sh --only java` | 1,565 checks in `Test` and 148 in `Test0`. The [standalone runner](../tests/test_reports.py) checks 207 programs by default. The batch run includes six loopback programs for a total of 213 |
| `./test.sh --only diff` | [OpenJDK comparison](#differential-testing-with-openjdk) matched 2,413 base cases plus 5 Gson and 13 Spring IoC cases available locally, for 2,431 in total. Requires the full Java 8 libraries |
| `./test.sh --only classloader` | [Eight checks](../tests/classloader/LoaderProbe.java) matched OpenJDK in interpreter, JIT and tiered JIT modes, covering delegation, isolation of identically named classes and concurrent loading |
| `./test.sh --only concurrency` | 12 combinations of thread count and execution mode, six reference runs and 18 runs covering the [Java Memory Model and class initialization](testing.en.md) passed |
| `./test.sh --only concurrent-gc` | 51 runs passed across the three modes, covering memory visibility, class initialization, [cross-thread reference transfers](../tests/concurrency/ConcurrentGcProbe.java), split arrays, recovery after heap exhaustion, reference queues and direct buffers |

[The JIT suite](../tests/jit.py) compares 227 lines of JitProbe output and checks that compiled code ran. [TieredProbe](../tests/jit/TieredProbe.java) checks calls between methods, GC, exceptions and cache eviction. [CollectionProbe](../tests/jit/CollectionProbe.java) covers virtual dispatch, synchronized calls, resizing and on-stack replacement.

### Reproducing CI

[Tomato CI](../.github/workflows/ci.yml) uses Corretto 8 for runtime libraries and JDK 17 for compilation and comparison. It checks class loading and JIT execution with both collectors. To reproduce the checks locally, install Python 3 and the [build tools](../README.en.md#quick-start), point `TOMATO_JAVA8_HOME` at a full JDK 8 installation, and keep JDK 17 on the path for `java` and `javac`.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
./build.sh
python3 tests/test_reports.py
python3 tests/unsafe.py
python3 tests/jit.py
python3 tests/concurrency/run.py --tomato bin/tomato --rounds 0
cargo build --locked --release --bin tomato
./test.sh --tomato target/release/tomato --only diff classloader concurrent-gc
python3 -B tests/classloader/run.py --tomato target/release/tomato --concurrent-gc
python3 -B tests/jit.py --tomato target/release/tomato --concurrent-gc
git status --short
```

## Running and adding regression tests

[Test.java](../jre/src/tomato/test/Test.java) runs the Java cases in sequence. [Result.report](../jre/src/tomato/test/Result.java) calls `System.out.println` to print each status, for example `tomato/test/Test99 passed`. These commands list failures and summarize the run.

```sh
mkdir -p target
cargo run --locked -- tomato/test/Test > target/java-tests.log
LC_ALL=C awk '
  /^tomato\/test\/[^ ]+ passed$/ { passed++ }
  /^tomato\/test\/[^ ]+ failed$/ { failed++; print }
  END { printf "%d passed, %d failed\n", passed, failed }
' target/java-tests.log
```

The recorded run produced **1,565 results, 1,565 passed, 0 failed**. A class name can appear many times because one class can report multiple results. **Check both the total and the failure count.** The process can exit with status 0 even if an individual check failed.

- [ComparisonMatrixTest](../jre/src/tomato/test/ComparisonMatrixTest.java) reports 328 input pairs.
- [RegexMatrixTest](../jre/src/tomato/test/RegexMatrixTest.java) combines 14 patterns with 14 inputs for 196 results.
- [TypeMatrixTest](../jre/src/tomato/test/TypeMatrixTest.java) checks 14 values against 14 target types for 196 results.
- [ReflectArrayMatrixTest](../jre/src/tomato/test/ReflectArrayMatrixTest.java) combines 16 element types with 25 dimension sets, including zero and negative lengths and elements that are themselves arrays.

[ObjectStreamTest](../jre/src/tomato/test/ObjectStreamTest.java) checks Java serialization with an explicit `serialVersionUID`, superclass constructors, transient fields, reference identity, cycles, collections, stream resets, and invalid headers. Run it with `./bin/tomato tomato/test/ObjectStreamTest`. The bundled Windows runtime lacks the SHA provider used to compute default serial version IDs. Use the [full Java 8 libraries](usage.en.md#using-a-full-java-8-runtime) for the array and default ID checks below.

[JdkRuntimeTest](../jre/src/tomato/test/JdkRuntimeTest.java) covers inherited thread-local variables, two threads calling `ConcurrentHashMap.merge`, `Random.ints`, UTF-16BE encoding, widening conversions in reflective array access, and wrapping constructor exceptions.

[MethodDispatchTest](../jre/src/tomato/test/MethodDispatchTest.java) covers cross-package overriding, multilevel inheritance, default interface methods, and access checks. A same-named method in another package cannot directly override a package-private method. If an intermediate class in the original package overrides it as `public`, a subclass in another package can override that method. Run `./bin/tomato tomato/test/MethodDispatchTest` to see this group alone.

[test_reports.py](../tests/test_reports.py) checks console output using the built `bin/tomato` and `bin/tomato-tests.jar`. It runs `Test` and the legacy `Test0` entry point, then launches individual tests and checks class names and status line counts. Unexpected standard output from either suite entry point also fails the check. By default it checks 207 standalone entry points. Add `--loopback` for six more tests requiring local ports.

```sh
python3 tests/test_reports.py
```

Run `cargo run --locked -- tomato/test/BigDecimalTest` to check rounding of monetary values and scientific notation. Other standalone tests cover [hash collisions](../jre/src/tomato/test/HashMapTest.java), [in-memory streams and EOF exceptions](../jre/src/tomato/test/DataStreamTest.java), [shallow copies](../jre/src/tomato/test/ObjectCloneTest.java), and [special floating-point values](../jre/src/tomato/test/MathSpecialValuesTest.java).

[FileTest](../jre/src/tomato/test/FileTest.java) requires write access to the system temporary directory. It creates a file exclusively and deletes it when finished. The regular regression suite opens no listening ports.

### Adding a test

Java code reports each result explicitly. The `ireturn` instruction simply passes back an integer. Returning the same integer from an ordinary method produces no test output. The suite uses `Result.report` for each call. Standalone tests can use `Result.check` to print `failed` before throwing `AssertionError`.

1. Create a class under `jre/src/tomato/test/` and have `test()` return [Result.SUCCESS or Result.FAILED](../jre/src/tomato/test/Result.java).
2. Register the call in [Test.java](../jre/src/tomato/test/Test.java), for example `report(99, new Test99().test());` or `reportTest("NullArrayAccess", NullArrayAccessTest.test());`. For a standalone entry point, see `Result.check("BigDecimalTest", test());` in [BigDecimalTest.main](../jre/src/tomato/test/BigDecimalTest.java).
3. Rebuild the Java code, run the new case on its own, then run the full suite and compare the existing results.

### Rust tests

Rust tests can construct constant pools and frames directly to exercise bytecode that is difficult to express in Java source.

```sh
cargo test --locked
cargo test --locked --release
```

**All 139 Rust tests passed** in the recorded run.

- [Instruction checks](../tests/invalid_bytecode.rs) cover empty stacks, native arguments, uninitialized locals, overwritten wide slots, and incomplete switch tables.
- [Class file parsing](../src/classloader/class_loader.rs) covers truncating a minimal class at every byte, invalid constant pool indices, and out-of-range exception tables.
- [Array instructions](../tests/array_bytecode.rs) cover truncated instructions, bad constant pool indices, insufficient operands, and eight load/store pairs across nine element types.
- [Shared runtime tests](../tests/shared_runtime.rs) use two Rust threads to verify independent stacks, shared arrays, and execution of stack and array instructions while another thread holds the class registry write lock.
- [Dynamic invocation tests](../tests/invokedynamic.rs) cover reserved bytes, truncated bootstrap arguments, and independent caching of linkage errors at each call site.
- Other integration tests cover [field descriptors](../tests/field_descriptor.rs), [constant pool index widths](../tests/ldc.rs), [operand stack slot widths](../tests/operand_stack.rs), and [wide instructions and long jumps](../tests/wide.rs).

## Native inventory and Unsafe tests

```sh
python3 tests/native_inventory.py
python3 tests/unsafe.py
```

The [inventory script](../tests/native_inventory.py) reads `bin/lib/rt.jar` if installed, falling back to `jre/lib/rt.jar`. Use `--jar` to select another Java 8 library. Each row in `target/native-inventory.csv` lists a class, method, descriptor and dispatch match (exact, wildcard or missing). This static scan of the Rust dispatch table cannot verify runtime behavior.

The [Unsafe tests](../tests/unsafe.py) run the same Java 8 bytecode on OpenJDK 17 and Tomato in `-Xint`, `-Xjit` and `-Xjit-tiered` modes. The three Java 8 monitor methods and `defineClass` have separate assertions on Tomato. [Rust tests](../src/native/sun/misc/unsafe.rs) check invalid ranges, failed reallocations and reference slot protection without executing invalid memory accesses on OpenJDK.

Optionally run `python3 tests/unsafe.py --fastjson ruoyi-admin.jar` to extract only Fastjson2 and compare JSON serialization of Chinese text. You can also pass a standalone Fastjson2 JAR and repeat `--fastjson` to check multiple versions.

## Concurrent execution and Full GC

```sh
cargo build --release --locked
python3 tests/concurrency/run.py --rounds 11
```

The [runner](../tests/concurrency/run.py) compiles [ConcurrentProbe](../tests/concurrency/ConcurrentProbe.java) once with JDK 17 targeting Java 8. It compares OpenJDK with the Tomato interpreter, regular JIT and tiered JIT using 1, 2, 4 and 8 workers. Tomato runs with a 512 KiB heap. The test requires a Full GC in each run and checks that the regular JIT executed the worker's write method. It covers class initialization success and failure, waiting inside a static initializer, volatile publication, atomic updates, and writes to adjacent array elements.

Run `./test.sh --only concurrency concurrent-gc unsafe` to compare with OpenJDK. Each collector runs six programs covering 26 cases on a 4 MiB heap in all three execution modes. Tiered mode uses `-Xjit-sync` to check that compiled code completes both a static `volatile` store and object publication.

- [MemoryModelProbe](../tests/concurrency/MemoryModelProbe.java) and [InitializationProbe](../tests/concurrency/InitializationProbe.java) cover field visibility, synchronized methods, class initialization races and failure.
- [SynchronizationProbe](../tests/concurrency/SynchronizationProbe.java) checks startup, termination, interrupts, wait sets and the ordering of accesses to different volatile variables.
- [PublicationProbe](../tests/concurrency/PublicationProbe.java) checks exceptional constructor exits, reflective writes, atomic classes and stream replacement.
- [FinalizationProbe](../tests/concurrency/FinalizationProbe.java) checks constructor visibility, queued cycles, resurrection, phantom delivery, cloning and failed constructors.
- [RacyAccessProbe](../tests/concurrency/RacyAccessProbe.java) checks default values, cyclic dependencies, adjacent bytes and wide fields. A separate [UnsafeProbe](../tests/unsafe/UnsafeProbe.java) checks visibility across Unsafe operations and Java bytecode.

The command `./test.sh --only concurrency` also runs [ReferenceProbe](../tests/concurrency/ReferenceProbe.java). It checks 1,000 weak references, phantom delivery, cycles, strongly reachable targets, `WeakHashMap` and soft references under memory pressure. The direct memory case retains a live view while allocating 64 one-MiB buffers under a 16 MiB limit. Only the JDK requests collection during that test.

Use `--rounds 0` for correctness checks only, as in CI. Use `--benchmark-only` and `--tomato PATH` to time a different build. After warmup, each worker performs 1.6 million iterations on its own data. One iteration increments a field and an array element. Throughput uses the median elapsed time from releasing the workers through joining them. This workload does not measure startup or web latency.

Run `./test.sh --only concurrent-gc` to check [split arrays](../tests/concurrency/FragmentationProbe.java) and [cross-thread graph transfers](../tests/concurrency/ConcurrentGcProbe.java). Run `./test.sh --only bench-gc` to compare [worker sampling gaps](runtime.en.md#concurrent-gc).

The concurrent suite starts and joins 32 short-lived threads during collection and checks cycles held in their local variables. The [recovery test](../tests/concurrency/GcRecoveryProbe.java) exhausts a 1 MiB heap 100 times per execution mode, checks live data and retries allocation. The [collector failure test](../src/memory/gc.rs) triggers a worker failure for each collector in a separate process and checks its diagnostic and exit status.

Run `./test.sh --only gc-stress` to add a 30-minute [allocation test](../tests/concurrency/GcStress.java). Eight threads exchange cyclic graphs on an 8 MiB heap. The program checks progress every two seconds and lets allocation trigger collection while the workers run. CI also runs the two checks below.

```sh
python3 -B tests/classloader/run.py --concurrent-gc --tomato bin/tomato
python3 -B tests/jit.py --concurrent-gc --tomato bin/tomato
```


## Differential testing with OpenJDK

Run [tests/differential.py](../tests/differential.py) from the project root with Python 3, Cargo, and a JDK. The reference runs used OpenJDK 17. Install the [matching Java 8 libraries](usage.en.md#using-a-full-java-8-runtime) first. The script prefers `TOMATO_JAVA8_HOME` and falls back to the Java 8 libraries in `bin/lib/`.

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
| [ArithmeticProbe](../tests/java/ArithmeticProbe.java) | Arithmetic, remainders, bitwise operations, and shifts on `int` and `long` | 220 |
| [RuntimeApiProbe](../tests/java/RuntimeApiProbe.java) | First use of `SecureRandom`, atomic integers, references and arrays, lock reentry, encodings, byte order, CRC32, time zones, currencies, class loaders, resources, constructors, files, directories, RuntimeMXBean, static constants, and checked exceptions | 34 |
| [NetworkProbe](../tests/java/NetworkProbe.java) | Network interface enumeration and lookup by name, IPv4, IPv6, localhost, unresolved addresses, library naming, thread groups, socket options, and invalid states | 17 |
| [AnnotationProbe](../tests/java/AnnotationProbe.java) | Annotations on classes, methods, parameters, and type uses, plus defaults, proxies, inner classes, and package objects | 12 |
| [NioProbe](../tests/java/NioProbe.java) | 400 path combinations, directory iteration and permissions, file copies, scatter/gather file I/O, seeking, and truncation | 421 |
| [ObjectStreamProbe](../tests/java/ObjectStreamProbe.java) | Serialized bytes for classes with and without a static initializer, float and double arrays, and rejection of non-serializable objects | 5 |
| [ZipProbe](../tests/java/ZipProbe.java) | Chunked compression and decompression, empty input, compression levels, raw DEFLATE, and exceptions | 31 |
| [MainProbe](../tests/java/MainProbe.java) | Entry validation, inherited and native main methods, initialization failures and waiting for the main thread to exit | 12 |
| [JarProbe](../tests/launcher/JarProbe.java) | Standalone JAR launch, class loaders, test JAR isolation, manifests, arguments, resources, inner classes, and JarFile reads | 14 |
| InvalidBytecode | `ClassFormatError` or `VerifyError` and exit codes for fields marked both `final` and `volatile`, malformed classes, truncated instructions, bad locals, and invalid native calls | 31 |
| [VerifyProbe](../tests/differential.py) | Compare OpenJDK with all three Tomato modes on unused methods, branches, stack maps, uninitialized objects, handlers and a Java loader catching `VerifyError` | 65 |
| [LinkageProbe](../tests/differential.py) | Compare names, access checks, final superclasses, class and interface swaps, and circular interfaces in all three modes against OpenJDK | 11 |
| [StringProbe](../tests/java/StringProbe.java) | UTF-16 code units, case conversion, identity, hash codes, search and bounds | 34 |
| [InvokeProbe](../tests/java/InvokeProbe.java) | Interface dispatch, failed class initialization and native calls | 14 |
| [AccessProbe](../tests/launcher/access/AccessProbe.java) | A caller compiled against a library later replaced by a more restrictive version, including field access, calls, reflection, exceptions, and initialization | 55 |
| [OperandProbe](../tests/launcher/OperandProbe.java) | Narrow integer truncation, field and method return types, interface argument slots, and missing declarations or implementations | 17 |
| RegressionProbe | Return codes from no-argument static `int` tests called directly in Test.java | 292 |
| WideProbe | Generated methods with more than 255 locals and jumps beyond 32 KiB | 3 |
| [StandardStreamsProbe](../tests/java/StandardStreamsProbe.java) | UTF-8 input, object output, standard error, formatting, and unexpected output | 4 |
| [UncaughtProbe](../tests/java/UncaughtProbe.java) | Complete uncaught exception traces, including causes and suppressed exceptions | 1 |

These **2,413 checks** overlap with the regression suite. Count them separately. Missing or duplicate output, a timeout, an abnormal exit, or a mismatch makes the script exit with a nonzero status. For example, `cmp/float/4/5` identifies a comparison between elements 4 and 5 in the floating-point input array.

If you have Gson 2.9.0 locally, enable the optional [Gson checks](../tests/gson). The script adds Gson classes only to the temporary JAR. Five extra checks cover streaming reads and writes, JSON round trips with private fields, arrays and nested objects, and invalid field values. This brings the total to **2,418 checks**.

```sh
python3 tests/differential.py --gson "$HOME/.m2/repository/com/google/code/gson/gson/2.9.0/gson-2.9.0.jar"
```

## Framework checks

### Rerunning the 25 framework checks

Install the [full Java 8 libraries](usage.en.md#using-a-full-java-8-runtime) first. JCE requires a cryptography provider. Apache HttpClient and OkHttp initialize TLS components even for plain HTTP requests. Run the following commands from the project root.

```sh
cargo build --release --locked --bin tomato

# Fetch missing dependencies from Maven Central on the first run
python3 tests/frameworks/run.py --tomato target/release/tomato --download

# Rerun selected groups offline once dependencies are cached
python3 tests/frameworks/run.py --tomato target/release/tomato --group Json Excel
```

Both processes must exit normally and produce identical standard output line by line. Logs go to `target/framework-results/`. See the [individual results and dependency notes](../tests/frameworks/README.md). These 25 checks run separately from `Test.java` and the differential suite. Spring IoC uses the differential command below.

### Redis and Jedis

The [runner](../tests/frameworks/redis_check.py) starts a separate Redis process on an ephemeral loopback port, disables persistence, and stops it on exit. Install `redis-server` and build Tomato first. The recorded run used Redis 8.8.0, Jedis 3.9.0, and the full Java 8 libraries.

```sh
cargo build --release --locked --bin tomato
python3 -B tests/frameworks/redis_check.py --download
```

[RedisChecks](../tests/frameworks/RedisChecks.java) covers 16 cases. Eight check ping, strings, expiration, hashes, EXEC, DISCARD, WATCH and serialized objects exchanged between the two VMs. Eight exercise connection reuse, transaction cleanup, JMX registration, waiting, reconnection, close, timeout and recovery. JMX coverage is limited to registration and removal. Reading pool attributes through JMX still fails. TLS and clustering are untested. Omit `--download` with cached dependencies. For the integrated test see [Spring Boot with Redis](web.en.md#spring-boot-with-redis).

### Lettuce and Redisson

Run `./test.sh --only lettuce redisson boot-nested-lettuce --download` to test both clients and Spring Boot. [The runner](../tests/frameworks/redis_netty.py) isolates their dependencies and uses an ephemeral standalone Redis for each client. OpenJDK writes a value that all three Tomato modes read back. [Lettuce](../tests/frameworks/LettuceChecks.java) checks sync, async and reactive operations, including a transaction. [Redisson](../tests/frameworks/RedissonChecks.java) uses the default codec with a small connection pool and tests lock contention between threads. The nested Boot JAR uses Lettuce for the same 38 HTTP, cache and shutdown checks as Jedis. These tests use loopback IP addresses and do not cover external DNS resolution, TLS or clustering.

### MySQL JDBC and MyBatis

The [database script](../tests/frameworks/jdbc.py) packages the [Java checks](../tests/frameworks/JdbcChecks.java), [XML mapper](../tests/frameworks/ItemMapper.xml), and dependencies into one temporary JAR. It runs the JAR on OpenJDK and Tomato against a real MySQL instance, validates query results and exceptions, and compares the recorded passes.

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

Tomato runs both programmatic and annotation-based IoC examples with Spring Framework 5.3.39. [SpringProbe](../tests/spring/SpringProbe.java) tests constructor injection and bean lifecycle, then explicitly registers a configuration class to check private field injection and singleton behavior after configuration enhancement.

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

The script adds the Spring classes and `META-INF/spring.factories` to a temporary `tomato-tests.jar`, leaving `bin/` untouched. The message `SpringProbe: 13 matched` means all 13 results matched OpenJDK. The total is **2,426 checks** with the default suite or **2,431** when you also pass `--gson`.

Generated proxies are registered under their defining loaders. Spring uses CGLIB to enhance the default `@Configuration` class. Calling an `@Bean` method directly on the configuration object still returns the container's singleton. These 13 tests cover IoC only. General AOP remains untested. See [Spring Boot Web](web.en.md#spring-boot-web) for component scanning and web startup. A separate non-web application also read `application.properties` and ran a `CommandLineRunner`.
