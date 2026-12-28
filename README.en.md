# Tomato

[简体中文](README.md) | English · [GitHub](https://github.com/kgagag/tomato) · [Gitee](https://gitee.com/dogqin/tomato)

Tomato is an experimental Java 8 virtual machine I wrote in Rust. It executes Java 8 standard library bytecode directly, manages its own threads and heap, and supports tiered JIT compilation, Full GC and concurrent GC.

I ran a [Spring Boot 2.7.18 order service](docs/web.en.md#spring-boot-web) on Tomato and tested [RuoYi 4.8.4 for an hour](docs/web.en.md#one-hour-ruoyi-stability-test) on a single machine. All 42,041 requests in the RuoYi test returned the expected HTTP status and application results.

## Quick start

Install rustup, JDK 17 and Maven. The repository includes the Java 8 libraries needed for the example. On Windows, follow the [build instructions](docs/usage.en.md#build).

```sh
git clone https://github.com/kgagag/tomato.git
cd tomato
./build.sh
./bin/tomato tomato/test/ThreadCounterDemo
```

[Two threads](jre/src/tomato/test/ThreadCounterDemo.java) each call a synchronized method on the same counter 1,000 times. Once both finish, the main thread prints `synchronized count=2000`. [Enable JIT logging](docs/usage.en.md#running-with-the-jit) to see the loop switch to machine code.

Tomato defaults to the interpreter, Full GC and a 4 MiB heap limit. To run your own Java 8 application with the tiered JIT and concurrent GC, replace `app.jar` with the path to your executable JAR.

```sh
./bin/tomato -Xjit-tiered -Xgc:concurrent -Xmx512m -jar app.jar
```

[Install the full Java 8 libraries](docs/usage.en.md#using-a-full-java-8-runtime) before running Spring Boot, HTTPS or the full framework suite. Use trusted code only. Bytecode verification has known gaps, and Tomato does not support class unloading or general JNI library loading. See [compatibility and limitations](docs/compatibility.en.md).

## What happens when the JVM executes `new`?

I'm a Java developer. I started Tomato **to prepare for job interviews**. If someone asked what happens when the JVM executes `new`, I wanted to walk them through my own code.

Take `new ThreadCounterDemo()` from the example. The [interpreter](src/interpreter/instructions/opcode_new.rs) resolves the class, checks that [class initialization](src/classloader/class_loader.rs) has completed, allocates space on the [heap](src/runtime/heap.rs) and pushes a 32-bit [compressed reference](docs/runtime.en.md#runtime-organization) onto the operand stack. The next instruction, `dup`, copies the reference. Then [`invokespecial`](src/interpreter/instructions/opcode_invoke.rs) calls the constructor.

Read more about [class loading, exceptions, threads and GC](docs/runtime.en.md) or [how the JIT generates machine code](docs/usage.en.md#running-with-the-jit). The [full JIT walkthrough](docs/jit.md) is in Chinese.

## Test results

| Workload | Local results |
| --- | --- |
| [Differential tests against OpenJDK](docs/testing.en.md#local-regression-results) | All 2,413 base checks and 18 additional Gson and Spring IoC checks matched. |
| [Spring Boot and Redis](docs/web.en.md#spring-boot-with-redis) | Services on Tomato and OpenJDK read each other's orders, shared a cache and invalidated entries. |
| [One million objects](docs/benchmarks.en.md#memory-use-for-one-million-objects) | A 32 MiB Java heap held one million `User` objects. The test verified every object's fields after GC. |
| [54 single-threaded benchmarks](docs/benchmarks.en.md#single-threaded-jit-performance-against-openjdk) | All checksums matched. The geometric mean of tiered JIT execution time relative to OpenJDK 17 was 10.37×. |

[Build and JVM options](docs/usage.en.md) · [Tested frameworks](docs/compatibility.en.md#tested-frameworks-and-libraries) · [Testing guide](docs/testing.en.md) · [Benchmarks](docs/benchmarks.en.md)

Tomato's source code uses the [MIT License](LICENSE). The Java runtime and third-party code retain their respective licenses. Contact <kgagag@163.com>.
