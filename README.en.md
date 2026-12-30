# Tomato

[简体中文](README.md) | English · [GitHub](https://github.com/kgagag/tomato) · [Gitee](https://gitee.com/dogqin/tomato)

Tomato is an experimental Java 8 virtual machine written in Rust. It executes Java 8 standard library bytecode directly and runs a [Spring Boot 2.7.18 order service](docs/web.en.md#spring-boot-web) and [RuoYi 4.8.4](docs/web.en.md#run-the-original-executable-jar). It has its own interpreter, JIT backends for ARM64 and x86-64, and two garbage collectors.

I'm a Java developer. I started Tomato to prepare for job interviews. I wanted to walk through my own code and explain what happens when you write [`new User()`](docs/runtime.en.md#what-do-allocation-and-field-instructions-cache). How does the JVM allocate memory, call the constructor, and find the object again?

## Quick start

Install rustup, JDK 17, and Maven. The repository includes the Java 8 libraries needed for this example. On Windows, follow the [build instructions](docs/usage.en.md#build).

```sh
git clone https://github.com/kgagag/tomato.git
cd tomato
./build.sh
./bin/tomato tomato/test/ThreadCounterDemo
```

In [this example](jre/src/tomato/test/ThreadCounterDemo.java), two threads each increment a shared counter 1,000 times. The main thread waits for both to finish and prints `synchronized count=2000`.

Tomato defaults to the interpreter, Full GC, and a 4 MiB heap limit. Replace `app.jar` with your executable Java 8 JAR to try the tiered JIT and concurrent GC. See [build targets and validation](docs/usage.en.md#build).

```sh
./bin/tomato -Xjit-tiered -Xgc:concurrent -Xmx512m -jar app.jar
```

**Run trusted code only.** Bytecode verification has known gaps. Tomato does not yet support class unloading or general JNI library loading. [Install the full Java 8 libraries](docs/usage.en.md#using-a-full-java-8-runtime) before running Spring Boot or using HTTPS.

## Execution and memory management

- The [JIT compiler](src/jit/compiler.rs) translates stack operations in hot methods and loops into a typed intermediate representation, [allocates registers](src/jit/backend/alloc.rs), and emits [ARM64](src/jit/backend/arm64/mod.rs) or [x86-64](src/jit/backend/x86_64/mod.rs) machine code. When compiled code encounters an unsupported instruction, the interpreter resumes at the corresponding bytecode position.
- The [Java heap](docs/runtime.en.md#runtime-organization) uses 4-byte references and 4-byte headers for ordinary objects. Full GC pauses application threads and compacts the heap. Concurrent GC marks and sweeps without moving objects while application threads run.
- Both collectors support [batch allocation](src/jit/compiler/fill.rs). In a loop such as `a[i] = new Point(i, i + 1)`, the JIT can reserve space for eight objects at once when the constructor only assigns integer arguments to its own fields. During concurrent marking, the JIT registers the batch before publishing the objects.

## Local measurements

On macOS ARM64, revision `91cf9a21` and the previous Cranelift build each ran the [53 pure Java benchmarks](tests/benchmark/pure/README.md) once in `--quick` mode. Tomato's own JIT was faster in 39 cases and slower in 14. Its throughput was **1.29×** that of the older build, measured as the geometric mean of the per-test ratios. Both builds matched the OpenJDK 8 interpreter on every result.

The [RuoYi startup test](tests/frameworks/ruoyi/startup.py) launched one process per collector with the tiered JIT and a 512 MiB heap. Both passed the login form, session, and CAPTCHA refresh checks.

| RuoYi 4.8.4 | Full GC | Concurrent GC |
|---|---:|---:|
| Process launch to RuoYi's startup message | 13.03 s | 13.68 s |
| Process launch to first CAPTCHA received | 22.15 s | 24.95 s |

A [local PNG adapter](docs/web.en.md#run-the-original-executable-jar) rendered the CAPTCHA. Time to the first CAPTCHA includes HTTP requests and excludes browser rendering. This run stopped before submitting the login form. The [one-hour test](docs/web.en.md#one-hour-ruoyi-stability-test) covering login, queries, and notice management predates the JIT backend change.

## Documentation and tests

- [Build and JVM options](docs/usage.en.md) · [Tested frameworks and compatibility limits](docs/compatibility.en.md)
- [Class loading, exceptions, threads, and GC](docs/runtime.en.md) · [Using the JIT](docs/usage.en.md#running-with-the-jit) · [JIT internals (Chinese)](docs/jit.md)
- [Run the test suite with `./test.sh`](docs/testing.en.md) · [Reproduce the benchmarks](docs/benchmarks.en.md)

Tomato's source code uses the [MIT License](LICENSE). The Java runtime and third-party code retain their respective licenses. Contact <kgagag@163.com>.
