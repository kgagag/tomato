# Tomato

简体中文 | [English](README.en.md) · [GitHub](https://github.com/kgagag/tomato) · [Gitee](https://gitee.com/dogqin/tomato)

Tomato 是一个用 Rust 编写的实验性 Java 8 虚拟机。它直接执行 Java 8 标准库的字节码，自行管理线程和堆，支持 Full GC 和并发 GC。Tomato 自研的 JIT 把热点方法和循环编译成 ARM64 机器码。

我是一名 Java 程序员，最初写 Tomato 是为了面试找工作。我想用自己的代码讲清楚 JVM 执行 [`new User()`](docs/runtime.md#重复执行-new-和字段指令会缓存什么) 时如何分配内存、调用构造器。后来我用 Tomato 跑起了 [Spring Boot 2.7.18 订单服务](docs/web.md#运行-spring-boot-web)，还测试了[若依 4.8.4](docs/web.md#若依一小时稳定性测试) 的登录、查询和公告管理功能。

## 快速运行

安装 rustup、JDK 17 和 Maven。仓库自带示例所需的 Java 8 类库。Windows 用户请看[构建说明](docs/usage.md#构建)。

```sh
git clone https://gitee.com/dogqin/tomato.git
cd tomato
./build.sh
./bin/tomato tomato/test/ThreadCounterDemo
```

[示例](jre/src/tomato/test/ThreadCounterDemo.java)中的两个线程各调用同一个计数器的同步方法 1,000 次。主线程等待它们结束后输出 `synchronized count=2000`。

Tomato 默认使用解释器和 Full GC，堆上限为 4 MiB。JIT 目前仅面向 ARM64 的 macOS 和 Linux，其他平台请使用解释器。在 ARM64 上用分层 JIT 和并发 GC 运行自己的 Java 8 应用，将 `app.jar` 换成可执行 JAR 的路径。

```sh
./bin/tomato -Xjit-tiered -Xgc:concurrent -Xmx512m -jar app.jar
```

**请只运行可信程序。** 字节码验证仍有盲区，暂不支持类卸载和通用 JNI 动态库加载。运行 Spring Boot 或使用 HTTPS 前，请先[配齐 Java 8 类库](docs/usage.md#完整的-java-8-类库)。

## 文档与测试

- [构建与启动参数](docs/usage.md) · [框架实测与兼容性限制](docs/compatibility.md)
- [类加载、异常、线程与 GC](docs/runtime.md) · [从操作数栈到机器码](docs/jit.md)
- [用 `./test.sh` 批量验证](docs/testing.md) · [性能基准与复现方法](docs/benchmarks.md)

项目源码采用 [MIT 许可](LICENSE)。Java 运行库和第三方代码遵循各自的许可。联系邮箱为 <kgagag@163.com>。
