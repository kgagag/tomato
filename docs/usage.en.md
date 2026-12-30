# Building and running Tomato

[Tomato](../README.en.md) · [简体中文](usage.md) | English

[Build](#build) · [Run a JAR](#run-a-jar) · [GC](#choosing-a-garbage-collector) · [JIT](#running-with-the-jit) · [Without Maven](#building-without-maven) · [Java 8 libraries](#using-a-full-java-8-runtime)

## Build

The JIT targets little-endian ARM64 on macOS and Linux, and x86-64 on macOS, Linux and Windows. The port was exercised on Apple Silicon and under Rosetta. Linux x86-64 and Windows x64 require native validation on their respective operating systems. The Windows target is 64-bit only.

On Windows x64, use the MSVC Rust toolchain with the C++ build tools and Windows SDK. Set `TOMATO_JAVA8_HOME` to a full Windows JDK 8 for NIO. Use JDK 17 on PATH for building. Run `build.bat`, then `python tests/platform/run.py --tomato bin/tomato.exe`. On Linux use `./build.sh` and `python3 tests/platform/run.py --tomato bin/tomato`. The probe checks file channels, selector wakeup and loopback TCP in interpreter and tiered modes.

Use `-Xjit-tiered -Xjit-stats` to inspect the active CPU features. The x86-64 backend detects SSE4.1, POPCNT, LZCNT and AVX2 at runtime. ARM64 uses NEON on supported builds and checks for LSE at runtime.

Install rustup, JDK 17, and Maven. [rust-toolchain.toml](../rust-toolchain.toml) selects Rust 1.96.0 with rustfmt and Clippy. The repository includes a Java 8 [rt.jar](../jre/lib/rt.jar), so you can compile the examples to Java 8 bytecode with JDK 17. These commands have been tested on macOS with OpenJDK 17.

```sh
git clone https://github.com/kgagag/tomato.git
cd tomato
./build.sh
./bin/tomato tomato/test/ThreadCounterDemo
```

[ThreadCounterDemo](../jre/src/tomato/test/ThreadCounterDemo.java) starts two threads. Each calls a synchronized method 1,000 times on the same instance. The main thread waits for both with `join()`. Look for `synchronized count=2000`.

[build.sh](../build.sh) puts the VM, the original Java 8 class library, and a separate test JAR in `bin/`. On macOS you can also double-click [build.command](../build.command) in Finder. On Windows, run [build.bat](../build.bat) from the project root, then run `bin\tomato.exe tomato/test/ThreadCounterDemo`.

Run `./build.sh --pgo` for a release build with profile-guided optimization. The script runs a [separate Java workload](../jre/tools/PgoTraining.java) to collect a profile, then rebuilds Tomato using that profile. Both builds must match OpenJDK’s result before the script installs the optimized binary at `bin/tomato`. Plain `./build.sh` still installs a debug build.

PGO requires `llvm-profdata`. The script checks the Rust toolchain, PATH, and the Xcode command line tools on macOS. If needed, run `rustup component add llvm-tools` or set `LLVM_PROFDATA` to the full path of the tool. To benchmark the installed binary, run `python3 tests/benchmark/compare.py --tomato bin/tomato`.

Run the examples from the project root. Use slashes in class names and put VM options before the main class.

```sh
# Catch division by zero
./bin/tomato tomato/test/TryCatchTest01

# Run all registered Java regression tests
./bin/tomato tomato/test/Test
```

If you omit the main class, Tomato runs `tomato/test/Test`. The launcher respects `RUST_LOG` and `RUST_BACKTRACE`. To see elapsed time, try `RUST_LOG=info ./bin/tomato tomato/test/ThreadCounterDemo`.

## Run a JAR

You can also run a Java 8 application JAR with a `Main-Class` entry. Both forms pass the remaining arguments to `main(String[] args)`.

```sh
./bin/tomato -jar app.jar 番茄 "hello world"
./bin/tomato app.jar 番茄 "hello world"
```

The launcher reads the main section of the manifest, including continuation lines. It exits with status 2 if the JAR path is missing, the file cannot be opened, or the main class declaration cannot be read. Package application classes and dependencies in the same JAR. JDK 8 resource lookup can use the manifest's `Class-Path` to let Spring scan a directory for components.

**Spring Boot 2 nested JARs.** For `org.springframework.boot.loader.JarLauncher`, Tomato reads `Start-Class` and calls the application's `main` directly. The [launcher](../src/classloader/boot_jar.rs) extracts `BOOT-INF/classes` and each dependency JAR to a private temporary directory. It follows `BOOT-INF/classpath.idx` when present and archive order otherwise. The original archive and the individual libraries stay intact. The launcher cleans up after a normal exit, a startup failure or an interrupted extraction. Forced termination can leave temporary files.

**If startup fails**, check standard error. When the main class fails to initialize, Tomato prints the Java stack trace and cause chain and exits with status 1. If the VM runs out of heap during bootstrap, `heap` and `requested` report the heap capacity and the attempted allocation in bytes.

**Launcher limits** apply independently of `-Xmx`. The application manifest and Boot's `classpath.idx` are each limited to 4 MiB. The outer Boot archive can contain up to 100,000 entries. Extracted application files and dependency JARs share a 2 GiB disk budget. Dependency JARs can contain up to 1,000,000 entries in total. Exceeding a limit returns status 2. These checks only cover launcher operations. Use trusted application archives.

An optional sibling directory named `<jar>.d/` takes precedence on the class path and can override classes and resources. Only use trusted directories. Spring Boot decides whether to run background initialization for nested launches. This launch path gives the extracted classes and dependencies to the system loader. Boot's own loader and nested URL protocol remain outside this path.

After changing Rust code, use `cargo run --locked -- tomato/test/Test` to compile and run the latest version. After changing Java code, run `./build.sh` again to rebuild `tomato-tests.jar`.

## Choosing a garbage collector

The Java heap defaults to 4 MiB. Set its size with `-Xmx`. You can choose the collector independently of the JIT. Run this [two-thread test](../jre/src/tomato/test/FullGcThreadTest.java) on a 256 KiB heap to trigger frequent collections.

```sh
./bin/tomato -Xgc:full       -Xmx256k -verbose:gc tomato/test/FullGcThreadTest
./bin/tomato -Xgc:concurrent -Xmx256k -verbose:gc tomato/test/FullGcThreadTest
```

Each run should print `tomato/test/FullGcThreadTest passed` twice. The first check reads an array after its owner wakes up. The second verifies the results of two threads allocating arrays concurrently. Look for `[Full GC #…]` or `[Concurrent GC #…]` on standard error with `-verbose:gc`.

| Mode | Java workers | Free space |
| --- | --- | --- |
| [Full GC](runtime.en.md#full-gc) (default, `-Xgc:full`) | All workers pause at safepoints until collection finishes | The collector moves live objects to the front of the heap, leaving one contiguous free region |
| [Concurrent GC](runtime.en.md#concurrent-gc) (`-Xgc:concurrent`) | Each worker resumes after reporting its stack references. A background thread marks and sweeps | Live objects stay in place. The allocator merges adjacent free blocks and can spread one object across several blocks |

Concurrent GC starts with a threshold of 70% heap usage. During marking, workers report both the old and new values on strong reference writes so the [collector](../src/memory/concurrent_gc.rs) can still find live objects. The collector never switches to Full GC. A thread calling `System.gc()` waits for a collection to finish. An allocating thread may also wait for space.

Java code can catch `OutOfMemoryError`, release references and retry. If a [GC worker](../src/memory/gc.rs) panics or its channel disconnects during collection, the heap may be partially updated. Tomato writes a diagnostic to standard error and exits with status 1. This terminates the host process even when Tomato is embedded in a Rust application.

**What if no single block is large enough?** The [fragmentation test](../tests/concurrency/FragmentationProbe.java) allocates 320 arrays of 4 KiB each on a 2 MiB heap, releases every other array and requests one 900 KiB array. In one run the [allocator](../src/memory/free_list.rs) used 74 blocks. The test checks an overlapping copy, the data after another collection and neighboring live arrays. The block count depends on the heap layout.

The gaps remain usable. [Accessing a split object](runtime.en.md#reusing-scattered-free-space) requires a segment lookup. JIT instructions that need contiguous addresses fall back to the interpreter. Alignment and thread-local reservations also consume space.

## Running with the JIT

Run the [two-thread counter](../jre/src/tomato/test/ThreadCounterDemo.java) again with the tiered JIT. This short program can finish before the background compiler does. To see the JIT in action, use `-Xjit-sync` to compile synchronously and lower the hotness threshold to 16.

```sh
./bin/tomato -Xjit-tiered -Xjit-sync -Xjit-threshold=16 -verbose:jit tomato/test/ThreadCounterDemo
```

Look for `executed loop` next to `run()` and `executed method` next to `increment()` on stderr. These lines confirm that the loop and method ran as machine code. A `promoted` entry means the optimized version replaced the baseline version. Log order can vary between threads. The final output should still be `synchronized count=2000`.

Choose one mode and place the VM options before the main class or `-jar`.

| Option | Execution | Default hotness threshold | Cache entries per thread |
| --- | --- | ---: | ---: |
| No option or `-Xint` | Interpret bytecode. `-Xint` overrides all JIT flags. | — | — |
| `-Xjit` | Compile optimized code directly for execution speed | 1,000 | 1,024 |
| `-Xjit-startup` | Reduce initial compilation cost and keep using baseline code | 1,000 | 4,096 |
| `-Xjit-tiered` | Compile baseline code first, then optimize entries that stay hot | 320 | 4,096 |

[The compiler](../src/jit/compiler.rs) maps Java operand stack values to virtual registers. Both [backends](../src/jit/backend/mod.rs) share [register allocation](../src/jit/backend/alloc.rs) and emit their own machine code. A long loop can switch to compiled code mid-execution even if its method runs only once. This is called on-stack replacement (OSR). In [tiered mode](jit.md#分层编译), Java threads translate bytecode and a background thread generates and publishes machine code. Threads can share compiled entries.

Use `-Xjit-threshold=1000` and `-Xjit-cache-entries=2048` to adjust the threshold and cache capacity. CLOCK gives recently reused entries a second chance when the cache fills. `-Xjit-stats` reports compilation and fallbacks at shutdown. `-Xjit-stats=500000` prints [cumulative statistics](jit.md#怎样看-jit-统计) every 500,000 entries into compiled code.

If a hot method needs a class that is still initializing, the regular and tiered JITs let the interpreter continue. When the method reaches the threshold again, the compiler checks whether the class is ready before [retrying compilation](../tests/jit/RetryProbe.java). If optimization fails, the existing baseline code remains available.

### How iteration works

The [collections benchmark](../tests/benchmark/CollectionsBench.java) traverses a `List<Integer>` and returns a checksum that depends on element order.

```java
int hash = 1;
for (int key : list) hash = 31 * hash + key;
return hash;
```

1. **Resolve the call.** The interpreter caches method resolution by constant pool index. The JIT can inline up to two receiver types per call site. When inlining stops, it can call a compiled method directly or resume the caller's machine code after the interpreter returns from a callee.
2. **Avoid repeated work.** [The loop optimizer](../src/jit/compiler/optimizer/loops.rs) starts on the original path. Once it establishes which references and lengths stay unchanged on the selected path, later iterations can reuse them, [combine bounds checks](../src/jit/compiler/optimizer/loops/bounds.rs) and keep some `int` fields of a small, unescaped object in registers. The iterator still lives on the heap. Each element is still loaded and type-checked.
3. **Preserve progress on exceptions.** On a null reference, type change or bounds failure, Tomato writes back completed iterations and retries the current iteration on the original path. [GuardProbe](../tests/jit/GuardProbe.java) checks that `items[cursor.index++]` advances the cursor exactly once when a load or cast fails.

This optimization uses instructions and data dependencies to select a path. It skips methods that access `volatile` instance or static fields. The chosen path must be free of external calls, synchronization and shared writes.

The JIT supports [field and array access](../src/jit/compiler/heap.rs), selected [recursive calls](../src/jit/compiler/recursion.rs), hot loops during class initialization, normal paths through methods with exception handlers, and synchronized instance methods. The interpreter handles contended monitor acquisition, static synchronized methods and exception dispatch. See the [implementation notes](jit.md) in Chinese.

## Building without Maven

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

## Why are there two JARs?

Tomato executes bytecode from the Java 8 standard library. For example, the JDK checks for repeated calls to `Thread.start()`, manages thread groups, and implements `join()`. When execution reaches a native method such as `start0()`, the interpreter calls [Rust code](../src/native/java/lang/thread.rs) to create the OS thread.

The [class loader](../src/classloader/class_loader.rs) looks in the working directory, `bin/`, and the directory containing the executable. It searches the standard library first, then selects one application JAR based on how you started Tomato. The old `rt-mod.jar` is no longer loaded.

Applications can load plugins through a [custom ClassLoader](../src/classloader/loader.rs) or a `URLClassLoader`. Two loaders defining the same binary name have separate types, static fields and initialization states. Delegating to a common parent lets them share interfaces. Run `./test.sh --only classloader` to compare with OpenJDK. Class unloading is still unsupported.

| File | Purpose |
| --- | --- |
| `rt.jar` | Bundled Java 8 standard library. A matching `lib/rt.jar` takes precedence when installed. |
| `lib/jce.jar`, `lib/jsse.jar`, `lib/resources.jar`, `lib/ext/sunjce_provider.jar` | Cryptography, TLS, and standard library resources, when installed |
| `lib/charsets.jar`, `lib/ext/bcprov.jar` | Optional character sets and the Bouncy Castle security provider |
| `tomato-tests.jar` | [Java tests](../jre/src/tomato/test) loaded when you specify a main class or use the default |
| `-jar app.jar` | Loads application classes, dependencies, and resources from `app.jar`. No test JAR is required. |

During [startup](../src/runtime/vm.rs), Tomato registers the main thread early so `Thread.currentThread()` can return it during construction. It calls the JDK's `ThreadGroup` and `Thread` constructors, runs `System.initializeSystemClass()` to set up system properties and standard streams, then initializes the system class loader before entering `main`.

At build time, [RuntimeData](../jre/tools/RuntimeData.java) copies time zone and currency data into `bin/lib/` and converts newer currency tables to the v2 format required by Java 8. A full JDK supplies XML serialization resources in `lib/resources.jar`. If that file is missing, the build adds encoding tables, entity tables, and default output properties to `tomato-tests.jar`. At runtime, `java.home` points to the parent of `lib/`. Include `lib/` when copying the installation.

## Using a full Java 8 runtime

The bundled `rt.jar` comes from Windows. It runs the entire `tomato/test/Test` suite on macOS, but lacks some security providers and resources. Windows NIO support is partial. For the NIO differential tests, cryptography, HTTPS, and the full framework suite on macOS, point the build at an extracted **Linux JDK 8 or JRE 8**. Your local JDK still compiles the code. Tomato reads only the libraries and data files from the Linux distribution.

```sh
TOMATO_JAVA8_HOME=/path/to/jdk8 ./build.sh
```

The build copies JCE, SunJCE, `java.security`, and the cryptography policy files. If the distribution includes JSSE, the build also installs its matching `rt.jar`, `jsse.jar`, `resources.jar`, trust store, time zone data, and currency tables under `bin/lib/`. JSSE depends on internal JDK APIs that vary between releases, so each run uses a single `rt.jar`. Tomato executes the bytecode itself.

This setup has been tested on macOS with the Linux distribution of Amazon Corretto 8. The repository does not ship these optional files. Subsequent builds reuse them. To restore the defaults, move `bin/lib/` to a backup location, unset `TOMATO_JAVA8_HOME` and `TOMATO_BCPROV_JAR`, and rerun `./build.sh`.

If a Java change seems to have no effect, check for an older `tomato-tests.jar` in the project root. It takes precedence over the one in `bin/`. Cargo only builds the Rust code.
