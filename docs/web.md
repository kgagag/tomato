# 用 Tomato 运行 Spring Boot 和若依

[Tomato](../README.md) · 简体中文 | [English](web.en.md)

[Spring Boot 示例](#运行-spring-boot-web) · [接入 Redis](#spring-boot-接入-redis) · [启动若依](#直接运行原版若依-jar) · [一小时实测](#若依一小时稳定性测试)

## 运行 Spring Boot Web

[BootChecks.java](../tests/frameworks/BootChecks.java) 用 `@SpringBootApplication` 启动内嵌 Tomcat 9.0.83。下面这个方法由 Spring MVC 5.3.39 调用，参数来自 HTTP 请求。

```java
@GetMapping("/hello")
public String hello(@RequestParam("name") String name) {
    return "Hello " + name;
}
```

### 自动验证

以下命令在 macOS 上验证过。构建使用本机 JDK 17、Maven 和 Rust，测试还需要 Python 3 和 curl。将第一行的路径换成解压后的 **Linux 版 JDK 8 或 JRE 8** 目录。Tomato 只读取其中的类库和数据文件，详见[运行库说明](usage.md#完整的-java-8-类库)。已安装这套类库时可以跳过第一行。

```sh
TOMATO_JAVA8_HOME=/path/to/jdk8 ./build.sh
cargo build --release --locked --bin tomato
python3 -B tests/frameworks/boot.py --download
python3 -B tests/frameworks/boot.py --nested --download
```

[boot.py](../tests/frameworks/boot.py) 从 Maven Central 补齐缺少的依赖，把应用、依赖和合并后的 `META-INF/spring.factories` 打进同一个临时 JAR。加上 `--nested` 后保留每个依赖 JAR，使用官方 Boot 2.7.18 启动器打包。脚本先用 OpenJDK 运行，再用 Tomato 运行，两边的堆上限都设为 128 MiB。依赖已缓存时可以省略 `--download`。

要连续检查 100 次启动，运行 `python3 -B tests/frameworks/boot.py --nested --cold-starts 100`。脚本先用 OpenJDK 验证一次，再逐次启动新的 Tomato 进程，使用分层 JIT。本机 100 轮全部正常关闭，Tomato 处理的 1,200 次 HTTP 请求都返回了预期结果。

默认使用内存存储和本地缓存。Python 客户端向每个服务发送 12 次请求，再检查应用关闭。[订单接口](../tests/frameworks/OrderController.java) 覆盖 Jackson 解析 JSON、Service 注入、路径参数和 `@RestControllerAdvice` 异常处理。连续查两次同一订单时，`@Cacheable` 让查询方法只执行一次。删除后，`@CacheEvict` 清除缓存，再查必须返回 404。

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

### Spring Boot 接入 Redis

安装 `redis-server` 后运行以下命令。脚本在本机回环地址上启动独立的临时 Redis，关闭持久化。

```sh
python3 -B tests/frameworks/boot.py --redis --download
./test.sh --only lettuce redisson boot-nested-lettuce --download
```

脚本同时启动两个启用 `redis` 配置的 Spring Boot 服务。第一条命令使用 Jedis。第二条命令单独测试 Lettuce 和 Redisson，再用 Lettuce 运行 Spring Boot 嵌套包。两种 Boot 配置都使用 Spring Data Redis 2.7.18。[RedisOrderStore](../tests/frameworks/RedisOrderStore.java) 用 `StringRedisTemplate` 生成订单号，用 `RedisTemplate` 保存可序列化的订单。两个服务各跑 13 项检查，另外 12 项验证双向互读、跨进程缓存命中和删除后失效。结束时脚本关闭两个应用和临时 Redis。

### 用浏览器或 curl 访问

自动测试结束后会删除临时 JAR。想自己发请求，可以在项目根目录运行下面的命令，复用同一套打包逻辑生成 `target/boot-web.jar`。更新示例后需要重新打包。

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

服务只监听 `127.0.0.1`。假设控制台打印 `PORT=58933`，在另一个终端执行下面的命令，把端口改成你看到的数字。也可以把地址粘贴到浏览器。

```sh
curl -i 'http://127.0.0.1:58933/hello?name=Tomato'
curl -i -H 'Content-Type: application/json' -d '{"product":"Tomato","quantity":3}' 'http://127.0.0.1:58933/orders'
curl -i 'http://127.0.0.1:58933/orders/1'
curl -i 'http://127.0.0.1:58933/orders/1'
curl -i 'http://127.0.0.1:58933/orders/reads'
```

刚启动的服务中，首笔订单的 ID 是 `1`。连续查询两次后，最后一条命令应返回 `{"reads":1}`。返回启动服务的终端，按回车关闭 Tomcat。看到 `tomato/test/BootClose passed` 表示应用上下文已关闭。

### 一次请求怎样进入 Controller

1. Tomcat 通过 `ServerSocketChannel` 接收连接。[Tomato 的 NIO 实现](../src/native/sun/nio/channel.rs) 用宿主系统的 `poll` 等待网络事件。等待前，线程先把栈里的引用交给 GC，其他线程可以继续执行。
2. Tomcat 解析 HTTP 请求，交给 Spring MVC 的 `DispatcherServlet`。Spring MVC 匹配 `/hello`，把查询参数 `name` 传给上面的 `hello()`。
3. Tomato 执行方法的字节码，得到字符串。Spring MVC 把它写入响应，Tomcat 再通过网络通道发给客户端。

**已知限制**　普通 JAR 测试中曾遇到两次偶发启动失败，一次是 `SimpleFormatter` 在[类初始化时竞争锁](compatibility.md#当前边界)，另一次是 `ZoneInfoFile` 初始化失败。后者在随后 8 次冷启动中未复现，原因还未确认。

## 若依 RuoYi 支持情况

Tomato 已启动[若依（RuoYi）4.8.4](https://github.com/yangzongzhuan/RuoYi/tree/cb0a9123cb9a95ea0dc2755387b111e34b0ad905) （`springboot2` 分支）的 `RuoYiApplication`。实测 Spring 初始化了 Shiro、MyBatis 和 Druid，连接本机 MySQL，原版嵌套 JAR 启动的内嵌 Tomcat 在 8090 端口响应 `GET /login`，返回 HTTP 200 和若依登录表单。

另用同一份 Java 8 字节码在 Tomato 和 OpenJDK 17 上做了三项业务逻辑对照测试，以下三项均通过。

| 测试方法 | 验证内容 |
| --- | --- |
| `SysMenuServiceImpl.getChildPerms()` | 传入顺序打乱的四个菜单，检查生成的三级菜单树及同级节点顺序 |
| `SysUser.isAdmin()` | 用户 ID 为 1 时返回 `true`，为 2 时返回 `false` |
| `AjaxResult` | 检查成功、警告和错误三种状态，确认成功响应的 `data` 保留了传入的菜单树 |

### 直接运行原版若依 JAR

先准备[完整的 Java 8 类库](usage.md#完整的-java-8-类库)和发布版 Tomato。以下示例假设同级目录的若依已完成 Maven 打包和建表，数据库配置在项目外的私有文件中。在 Tomato 根目录准备一次本地环境。已经有软链接和 `ruoyi-admin.jar.d/` 的机器可以跳过这一步。

```sh
ln -s ../RuoYi/ruoyi-admin/target/ruoyi-admin.jar ruoyi-admin.jar
python3 -B tests/frameworks/ruoyi.py ruoyi-admin.jar --local-config ../RuoYi/.local/local.properties
```

之后按需选择一种启动方式。

```sh
./bin/tomato -Xmx512m -jar ruoyi-admin.jar
./bin/tomato -Xjit -Xmx512m -jar ruoyi-admin.jar
./bin/tomato -Xjit-startup -Xmx512m -jar ruoyi-admin.jar
./bin/tomato -Xjit-tiered -Xmx512m -jar ruoyi-admin.jar
```

要在若依上试用[并发 GC](usage.md#选择垃圾收集器)，可运行 `./bin/tomato -Xjit-tiered -Xgc:concurrent -Xmx512m -verbose:gc -jar ruoyi-admin.jar`。[首张验证码的启动计时](#启动和首张验证码分别要多久)使用的是分层 JIT 和 Full GC。

看到 `若依启动成功` 后访问[登录页](http://127.0.0.1:8090/login)。本地测试中，演示账号通过验证码登录后，成功打开了首页、用户管理、角色管理和部门管理页面。勾选“记住我”后，移除会话 Cookie 仍能打开当前账号的首页。用户、角色、部门和菜单列表通过了只读查询检查。测试只覆盖了部分功能。

[准备脚本](../tests/frameworks/ruoyi.py)保留原始 JAR，在旁边的目录中设置回环端口、日志路径和 Ehcache 内存缓存，并放入[验证码控制器](../tests/frameworks/ruoyi/TomatoCaptchaController.java)。本机 JDK 在准备时生成字形，运行时 Tomato 绘制 PNG，若依和 Shiro 仍负责出题和校验。这个适配器只用于本地演示，Tomato 的原生 AWT 绘图功能仍不完整。

服务运行时，可用 `python3 -B tests/frameworks/ruoyi/check.py --port 8090` 检查验证码图片格式、刷新与缓存策略，不提交登录表单。

### 若依一小时稳定性测试

一个 Tomato 进程连续运行若依 4.8.4 一小时，**42,041 次请求全部通过 HTTP 状态和业务结果校验**。测试覆盖登录、用户、角色、部门、菜单和公告查询。每轮公告写入都在新增和修改后读回内容，删除后再确认查不到。测试库记录了新增、修改、删除各 116 次，结束时没有残留测试公告。

在 macOS ARM64 上，Tomato、独立的 MySQL 9.6 实例和压测客户端运行在同一台机器。Tomato 使用 `-Xjit-tiered -Xgc:concurrent -Xmx512m`。测试库使用若依样例数据，仅临时实例关闭了登录验证码。启动和预热不计入这一小时。

| 时间（分钟） | 登录会话 | 同时在途请求峰值 | 请求数 | P50 | P99 | 阶段末最近一次 GC 后的堆占用 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 0–15 | 10 | 4 | 4,521 | 43 ms | 83 ms | 153.5 MiB |
| 15–30 | 25 | 10 | 11,121 | 43 ms | 288 ms | 159.8 MiB |
| 30–45 | 50 | 21 | 21,892 | 40 ms | 542 ms | 170.6 MiB |
| 45–60 | 10 | 5 | 4,507 | 48 ms | 93 ms | 156.6 MiB |

每个会话使用同一测试账号独立登录，每次查询或整轮写入后等待 1.35 至 2.65 秒。表中延迟从客户端发出请求算到完成校验。降回 10 个会话后，P99 从 542 ms 回落到 93 ms。全程发生 53 次并发 GC，进程常驻内存（RSS）采样峰值为 1.47 GiB。

**慢请求集中在并发 GC 结束前。** 50 个会话阶段有 282 次请求超过 500 ms，其中 259 次（91.8%）在 GC 结束日志写入前两秒内发起。这个时间点按日志文件修改时间估算。仅凭时间重合无法确定 GC 暂停时长或延迟原因。此次单机测试未测最大吞吐量，也未覆盖长期运行和故障恢复。

### 启动和首张验证码分别要多久

在 macOS arm64 上，标签版（`pre-jit-redesign-v2`，`1a181ecc`）、新版和 OpenJDK 交替启动，各跑三个新进程。使用同一份若依 4.8.4 JAR、本地临时 MySQL 和 512 MiB 堆。两版 Tomato 都用 `-Xjit-tiered` 和 Full GC。下表取各项中位数，总耗时从启动进程算到收到完整的首张 PNG。

| 阶段 | Tomato 标签版 | Tomato 新版 | OpenJDK 17.0.19 |
| --- | ---: | ---: | ---: |
| 启动到成功日志 | 31.021 秒 | 31.722 秒 | 4.900 秒 |
| 请求登录页 | 1.245 秒 | 1.314 秒 | 0.304 秒 |
| 请求首张验证码 | 24.501 秒 | 20.426 秒 | 1.591 秒 |
| 从启动到拿到首张验证码 | 56.483 秒 | 53.726 秒 | 6.791 秒 |
| 同一会话刷新 | 32.5 毫秒 | 33.1 毫秒 | 4.7 毫秒 |

新版请求首张验证码的耗时减少了 16.6%，启动到成功日志慢了 0.701 秒，整个流程缩短了 4.9%。同一标签上次实测总耗时为 27.027 秒，OpenJDK 为 3.832 秒。同一标签的 Yauaa 冷解析也从上次的 8.819 秒变为本轮的 17.992 秒。耗时波动原因尚未确定，百分比只比较本轮数据。

首次创建会话会触发 Yauaa 加载规则、构建匹配器。[独立探针](../tests/frameworks/ruoyi/yauaa.py)从类初始化计时到首次取得操作系统和浏览器，三轮中位数从 17.992 秒降到 15.353 秒，缩短了 14.7%，OpenJDK 为 1.543 秒。探针使用同一份 JAR 中的依赖，Tomato 读取嵌套 JAR，OpenJDK 使用解包后的类路径。每次都校验 119 份规则文件、197,922 项匹配表、2,964 项范围表和两种浏览器的结果。

在仓库根目录运行 `python3 -B tests/frameworks/ruoyi/yauaa.py` 即可单测，无需 MySQL。可用 `--baseline 旧版可执行文件路径` 加入对照，或用 `--max-seconds 10` 检查本机的阶段目标。本轮未通过 10 秒门槛。[早期分层 JIT 的单次记录](jit-redesign.md#第一版实测)保留在设计文档中。

要在本机复测，先确保 8090 端口空闲，再运行 `python3 -B tests/frameworks/ruoyi/startup.py --mode Xjit-tiered`。[启动脚本](../tests/frameworks/ruoyi/startup.py)会启动新进程，测量启动、登录页、首张验证码和同一会话刷新验证码的耗时，最后停止该进程。测量 `getSession()` 内部耗时需要额外的计时代码。
