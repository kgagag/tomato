# Tomato

[简体中文](README.md) | English · [GitHub](https://github.com/kgagag/tomato) · [Gitee](https://gitee.com/dogqin/tomato)

Tomato is an experimental Java 8 virtual machine written in Rust. It runs Java 8 standard library bytecode directly, manages its own threads and heap, and offers both Full GC and concurrent GC. Tomato’s own JIT compiles hot methods and loops to ARM64 machine code. The JIT targets macOS and Linux on ARM64. Use the interpreter on other platforms.

I'm a Java developer. I started Tomato to prepare for job interviews. I wanted to walk through my own code to explain how the JVM allocates memory and calls a constructor when it executes [`new User()`](docs/runtime.en.md#what-do-allocation-and-field-instructions-cache). Since then, I've run a [Spring Boot 2.7.18 order service](docs/web.en.md#spring-boot-web) on Tomato and tested login, queries, and notice management in [RuoYi 4.8.4](docs/web.en.md#one-hour-ruoyi-stability-test).

## Quick start

Install rustup, JDK 17, and Maven. The repository includes the Java 8 libraries needed for this example. On Windows, follow the [build instructions](docs/usage.en.md#build).

```sh
git clone https://github.com/kgagag/tomato.git
cd tomato
./build.sh
./bin/tomato tomato/test/ThreadCounterDemo
```

In [this example](jre/src/tomato/test/ThreadCounterDemo.java), two threads each increment a shared counter 1,000 times. The main thread waits for both to finish and prints `synchronized count=2000`.

Tomato defaults to the interpreter, Full GC, and a 4 MiB heap limit. To use the tiered JIT and concurrent GC, replace `app.jar` with the path to your executable Java 8 JAR.

```sh
./bin/tomato -Xjit-tiered -Xgc:concurrent -Xmx512m -jar app.jar
```

**Run trusted code only.** Bytecode verification has known gaps. Tomato does not yet support class unloading or general JNI library loading. [Install the full Java 8 libraries](docs/usage.en.md#using-a-full-java-8-runtime) before running Spring Boot or using HTTPS.

## Documentation and tests

- [Build and JVM options](docs/usage.en.md) · [Tested frameworks and compatibility limits](docs/compatibility.en.md)
- [Class loading, exceptions, threads, and GC](docs/runtime.en.md) · [Using the JIT](docs/usage.en.md#running-with-the-jit) · [JIT internals (Chinese)](docs/jit.md)
- [Run the test suite with `./test.sh`](docs/testing.en.md) · [Reproduce the benchmarks](docs/benchmarks.en.md)

Tomato's source code uses the [MIT License](LICENSE). The Java runtime and third-party code retain their respective licenses. Contact <kgagag@163.com>.
