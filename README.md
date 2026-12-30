# Tomato

简体中文 | [English](README.en.md) · [GitHub](https://github.com/kgagag/tomato) · [Gitee](https://gitee.com/dogqin/tomato)

Tomato 是一个用 Rust 编写的实验性 Java 8 虚拟机，能直接执行 Java 8 标准库的字节码，运行 [Spring Boot 2.7.18 订单服务](docs/web.md#运行-spring-boot-web)和[若依 4.8.4](docs/web.md#直接运行原版若依-jar)。它有自己的解释器、ARM64 和 x86-64 两套 JIT 后端，以及两种垃圾收集器。

我是一名 Java 程序员，最初写 Tomato 是为了面试找工作。我想用自己的代码讲清楚一件事。写下 [`new User()`](docs/runtime.md#重复执行-new-和字段指令会缓存什么) 后，JVM 怎么分配内存、调用构造器，又怎么在下次访问时找到这个对象？

## 快速运行

安装 rustup、JDK 17 和 Maven。仓库自带示例所需的 Java 8 类库。Windows 用户请看[构建说明](docs/usage.md#构建)。

```sh
git clone https://gitee.com/dogqin/tomato.git
cd tomato
./build.sh
./bin/tomato tomato/test/ThreadCounterDemo
```

[示例](jre/src/tomato/test/ThreadCounterDemo.java)中的两个线程各调用同一个计数器的同步方法 1,000 次。主线程等待它们结束后输出 `synchronized count=2000`。

Tomato 默认使用解释器和 Full GC，堆上限为 4 MiB。把 `app.jar` 换成自己的 Java 8 可执行 JAR，可以同时启用分层 JIT 和并发 GC。支持的目标和实测范围见[平台说明](docs/platforms.md)。

```sh
./bin/tomato -Xjit-tiered -Xgc:concurrent -Xmx512m -jar app.jar
```

**请只运行可信程序。** 字节码验证仍有盲区，暂不支持类卸载和通用 JNI 动态库加载。运行 Spring Boot 或使用 HTTPS 前，请先[配齐 Java 8 类库](docs/usage.md#完整的-java-8-类库)。

## 执行与内存管理

- [自研 JIT](docs/jit.md) 将热点方法和循环中的栈操作转换为带类型的中间表示，再[分配寄存器](src/jit/backend/alloc.rs)，生成 [ARM64](src/jit/backend/arm64/mod.rs) 或 [x86-64](src/jit/backend/x86_64/mod.rs) 机器码。遇到 JIT 不支持的指令时，解释器从该指令接着执行。
- [Java 堆](docs/runtime.md#运行时怎么组织)用 4 字节引用定位对象，普通对象头占 4 字节。Full GC 暂停工作线程并压缩堆，并发 GC 在工作线程运行时标记和清扫，不移动对象。
- 两种 GC 都支持[批量分配](docs/jit.md#分配时怎样保证-gc-安全)。以 `a[i] = new Point(i, i + 1)` 为例，若构造器只把整数参数写入自身字段，JIT 可以在循环中一次为 8 个对象预留空间。并发标记期间，JIT 会在发布前登记整批对象。

## 本机实测

在 macOS ARM64 上，用 [53 项纯 Java 基准](tests/benchmark/pure/README.md)对比 `91cf9a21` 和使用 Cranelift 的旧版。单轮快测中，自研 JIT 有 39 项更快、14 项更慢，吞吐量是旧版的 **1.29 倍**（各项比值的几何平均）。两版计算结果都与 OpenJDK 8 解释器一致。

[若依启动测试](tests/frameworks/ruoyi/startup.py)使用分层 JIT 和 512 MiB 堆，两种 GC 各启动一次，均通过登录表单、会话和验证码刷新检查。

| 若依 4.8.4 | Full GC | 并发 GC |
|---|---:|---:|
| 从启动进程到若依报告启动成功 | 13.03 秒 | 13.68 秒 |
| 从启动进程到收到首张验证码 | 22.15 秒 | 24.95 秒 |

首张验证码由[本地 PNG 适配器](docs/web.md#直接运行原版若依-jar)绘制，累计时间包含 HTTP 请求，不含浏览器渲染。本轮未提交登录表单。登录、查询和公告管理的[一小时稳定性测试](docs/web.md#若依一小时稳定性测试)使用的是更换 JIT 后端前的版本。

## 文档与测试

- [构建与启动参数](docs/usage.md) · [框架实测与兼容性限制](docs/compatibility.md)
- [类加载、异常、线程与 GC](docs/runtime.md) · [JIT 启动参数与统计](docs/jit.md#怎样看-jit-统计)
- [用 `./test.sh` 批量验证](docs/testing.md) · [性能基准与复现方法](docs/benchmarks.md)

项目源码采用 [MIT 许可](LICENSE)。Java 运行库和第三方代码遵循各自的许可。联系邮箱为 <kgagag@163.com>。
