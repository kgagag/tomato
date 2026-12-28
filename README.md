# Tomato

简体中文 | [English](README.en.md) · [GitHub](https://github.com/kgagag/tomato) · [Gitee](https://gitee.com/dogqin/tomato)

Tomato 是我用 Rust 写的实验性 Java 8 虚拟机。它直接执行 Java 8 标准库的字节码，自己管理线程和堆，支持分层 JIT、Full GC 和并发 GC。

在 Tomato 上，我跑通了 [Spring Boot 2.7.18 订单服务](docs/web.md#运行-spring-boot-web)，也让[若依 4.8.4 连续运行了一小时](docs/web.md#若依一小时稳定性测试)。这次单机测试中，42,041 次请求全部通过了 HTTP 状态和业务结果校验。

## 快速运行

安装 rustup、JDK 17 和 Maven。仓库自带运行示例所需的 Java 8 类库。Windows 用户见[构建说明](docs/usage.md#构建)。

```sh
git clone https://gitee.com/dogqin/tomato.git
cd tomato
./build.sh
./bin/tomato tomato/test/ThreadCounterDemo
```

[两个线程](jre/src/tomato/test/ThreadCounterDemo.java)各调用同一个计数器的同步方法 1,000 次。主线程等它们结束后输出 `synchronized count=2000`。你还可以[打开 JIT 日志](docs/usage.md#开启-jit)，看计数循环怎样切换到机器码。

默认使用解释器和 Full GC，堆上限为 4 MiB。要用分层 JIT 和并发 GC 运行自己的 Java 8 应用，把 `app.jar` 换成可执行 JAR 的路径。

```sh
./bin/tomato -Xjit-tiered -Xgc:concurrent -Xmx512m -jar app.jar
```

运行 Spring Boot、HTTPS 或完整框架测试前，请先[配齐 Java 8 类库](docs/usage.md#完整的-java-8-类库)。Tomato 适合运行可信程序，字节码验证仍有盲区，暂不支持类卸载和通用 JNI 动态库加载。详见[兼容性与限制](docs/compatibility.md)。

## 从一条 `new` 指令读源码

我是个 Java 程序员，最初写 JVM 是**为了面试找工作**。如果面试官问“执行一条 `new` 指令时，JVM 做了什么？”，我想顺着自己写的代码讲清楚。

拿刚才的 `new ThreadCounterDemo()` 来说，[解释器](src/interpreter/instructions/opcode_new.rs)先解析类并确认它已[完成初始化](src/classloader/class_loader.rs)，再向[堆](src/runtime/heap.rs)申请空间，把 32 位[压缩引用](docs/runtime.md#运行时怎么组织)压入操作数栈。接下来的 `dup` 复制引用，[`invokespecial`](src/interpreter/instructions/opcode_invoke.rs) 才调用构造器。

更多实现细节见[类加载、异常、线程与 GC](docs/runtime.md)和[从操作数栈到机器码](docs/jit.md)。

## 实测与复现

| 场景 | 本机结果 |
| --- | --- |
| [与 OpenJDK 做差分测试](docs/testing.md#本地回归结果) | 2,413 项基础检查，加上 Gson 和 Spring IoC 的 18 项，结果全部一致 |
| [Spring Boot 与 Redis](docs/web.md#spring-boot-接入-redis) | Tomato 和 OpenJDK 上的两个服务可以互读订单，共享缓存并使其失效 |
| [百万对象的内存占用](docs/benchmarks.md#百万对象的内存占用) | 在 32 MiB Java 堆中保留 100 万个 `User` 对象，回收后逐个核对字段 |
| [54 项单线程基准](docs/benchmarks.md#单线程-jit-与-openjdk) | 校验值全部一致。分层 JIT 的耗时为 OpenJDK 17 的 10.37 倍（各项耗时比的几何平均） |

[构建与启动参数](docs/usage.md) · [框架实测清单](docs/compatibility.md#测过哪些框架和类库) · [测试指南](docs/testing.md) · [性能基准](docs/benchmarks.md)

项目代码采用 [MIT 许可](LICENSE)。Java 运行库和第三方代码遵循各自的许可。联系邮箱为 <kgagag@163.com>。
