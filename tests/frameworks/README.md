# 常用 Java 框架兼容性测试

以 OpenJDK 17 为对照，编译目标为 Java 8。**在 macOS 上使用 Linux 版 Corretto 8 类库，25 项全部通过。** 结果仅覆盖表中的操作。仓库自带的 Windows 版 `rt.jar` 缺少配套的加密和 TLS 类库，且 Windows NIO 无法处理 Unix 工作目录。

需要连接 MySQL 的 [JDBC 和 MyBatis 测试](../../docs/testing.md#mysql-jdbc-和-mybatis) 由 [jdbc.py](jdbc.py) 单独运行，不占这 25 项。默认只读，批量写入和事务测试需要显式传入 `--transactions`。

[Redis 和 Jedis](../../docs/testing.md#redis-和-jedis) 的 16 项测试由 [redis_check.py](redis_check.py) 启动独立的临时 Redis，包含连接池和两个虚拟机互读 Java 序列化对象。

[Spring Boot Web 测试](../../docs/web.md#运行-spring-boot-web) 由 [boot.py](boot.py) 单独运行。默认每个虚拟机各跑 13 项，覆盖 JSON 订单、异常处理、缓存与应用关闭。用 `--nested` 测试 Spring Boot 2 的原始嵌套 JAR 布局。加 `--redis` 使用 Jedis，加 `--lettuce` 使用 Lettuce。两种配置都通过 Spring Data Redis 验证两端互读订单、缓存命中和失效，共 38 项。

[Redis 客户端测试](redis_netty.py) 分别打包 [Lettuce](LettuceChecks.java) 和 [Redisson](RedissonChecks.java)，使用独立的临时 Redis。执行 `./test.sh --only lettuce redisson boot-nested-lettuce` 可同时复查客户端和 Spring Boot 集成。

## Netty 4.1.109.Final

[Netty 专项测试](netty_check.py) 单独运行，不计入上面的 25 项。它把[同一份 Java 8 测试程序](NettyChecks.java)交给 OpenJDK 17 和 Tomato 的 `-Xint`、`-Xjit`、`-Xjit-tiered` 执行。TCP 测试只监听 `127.0.0.1` 随机端口，分别用普通 Java Socket 测试 Netty 的服务端和客户端。

```sh
python3 tests/frameworks/netty_check.py
python3 tests/frameworks/netty_check.py --case server multi
```

缺少依赖时可加 `--download`。日志保存在 `target/framework-results/Netty-<用例>.<模式>.log`。任一用例失败时脚本返回非零退出码。

| 用例 | OpenJDK 17 | Tomato 三种模式 |
|---|---|---|
| 堆缓冲区、直接缓冲区、池化直接缓冲区 | 3/3 | 3/3 |
| UTF-8 拆包与多帧编解码、NIO 定时任务 | 2/2 | 2/2 |
| TCP 服务端回显、双连接和 65,537 字节二进制回显 | 2/2 | 2/2 |
| NIO 客户端主动连接、Netty 双端收发 | 2/2 | 2/2 |

## 复现

先在仓库根目录构建 Tomato，确保 `bin/` 中有 `tomato`、`rt.jar`、`tomato-tests.jar`、`lib/tzdb.dat` 和 `lib/currency.data`。需要 Python 3、支持 `javac --release 8` 的 JDK 和 curl。

```sh
# 要复现 25 项全部通过的结果，使用完整的 Java 8 类库和发布版解释器
TOMATO_JAVA8_HOME=/path/to/jdk8 ./build.sh
cargo build --release --locked
install -m 755 target/release/tomato bin/tomato

# 首次运行可从 Maven Central 下载本机缺少的依赖
python3 tests/frameworks/run.py --download

# 之后可以离线运行全部用例，或只运行指定组
python3 tests/frameworks/run.py
python3 tests/frameworks/run.py --group Json File Crypto Excel
python3 tests/frameworks/run.py --group Net
```

[run.py](run.py) 先查找 `target/framework-jars/` 和 `~/.m2/repository/`。每组把测试类和依赖 JAR 中的基础版本类与资源合入临时的 `tomato-tests.jar`，合并同名的 Java 服务声明。这个流程不验证多个 JAR 的类路径解析。每个用例分别启动 OpenJDK 和 Tomato，读取同一份临时 JAR 中的测试和依赖类，各用独立目录。Tomato 的堆上限设为 128 MiB。网络用例只访问脚本在 `127.0.0.1` 随机端口启动的 HTTP 服务。

Excel 组默认每个进程限时 120 秒，其他组为 30 秒。可用 `--timeout 60` 为所有组指定时限。可以用 `--tomato target/release/tomato` 指定可执行文件。标准输出、错误堆栈和退出码保存在 `target/framework-results/<用例名>.{java,tomato}.log`。

- `PASS` 表示两个进程成功退出且标准输出逐行一致。
- `FAIL` 表示 Tomato 抛错、超时、没有结果或输出不同。
- `BASELINE` 表示 OpenJDK 基准失败，该用例跳过 Tomato。

出现 `FAIL` 或 `BASELINE` 时脚本最终返回 1，期间继续执行其余用例。该套测试独立于 `Test.java` 和默认差分测试。

## 实测结果

### [JSON](JsonChecks.java)

| 用例 | 操作 | 结果或首个阻塞点 |
|---|---|---|
| GsonJson | Gson 2.9.0 对象往返，含中文、换行、整数数组 | 通过 |
| Jackson | Jackson 2.17.2 ObjectMapper 对象往返 | 通过 |
| JacksonStream | Jackson Core 流式解析并累加整数 | 通过 |
| Fastjson2 | Fastjson2 2.0.53 对象往返 | 通过 |
| HutoolJson | Hutool 5.8.38 对象往返 | 通过 |

### [网络](NetChecks.java)

| 用例 | 操作 | 结果或首个阻塞点 |
|---|---|---|
| ApacheHttp | Apache HttpClient 4.5.13 GET | 配齐 Java 8 运行库后通过 |
| HttpCore | Apache HttpCore 4.4.13 解析实际响应状态、头和正文 | 通过 |
| OkHttp | OkHttp 3.14.9 GET | 配齐 Java 8 运行库后通过 |
| HutoolHttp | Hutool HTTP GET | 通过 |
| OkioHttp | Okio 1.17.5 通过 Socket 收发 HTTP 报文 | 通过 |

五个用例都向本机 HTTP 服务发请求，检查中文响应。Apache HttpClient 和 OkHttp 默认客户端在发送明文请求前也会初始化 TLS 组件。另有[独立的 HTTPS 测试](../../docs/runtime.md#本机-https-测试)，用临时证书检查握手成功与信任链验证失败两条路径。

### [文件](FileChecks.java)

| 用例 | 操作 | 结果或首个阻塞点 |
|---|---|---|
| CommonsFile | Commons IO 2.15.0 FileUtils 写入、复制并读取 | 通过 |
| CommonsStream | Commons IO IOUtils 复制文件流 | 通过 |
| CommonsPath | Commons IO 规范化路径、提取扩展名 | 通过 |
| HutoolFile | Hutool FileUtil 写入、复制并读取 | 通过 |
| OkioFile | Okio 将 UTF-8 中文写入文件并读回 | 通过 |

### [加解密与摘要](CryptoChecks.java)

| 用例 | 操作 | 结果或首个阻塞点 |
|---|---|---|
| BouncyAES | Bouncy Castle 1.80 轻量 API 校验 AES-128 单分组密文和解密结果 | 通过 |
| JceAES | Java Cipher 使用同一测试向量 | 安装 JCE 后通过 |
| HutoolAES | Hutool AES 加密和解密 | 安装 JCE 后通过 |
| BouncySHA256 | Bouncy Castle 计算 SHA-256 | 通过 |
| CodecSHA256 | Commons Codec 1.16.0 计算相同输入的 SHA-256 | 通过 |

测试脚本从 `bin/lib/` 复制已安装的可选 JCE 文件，配置见[构建说明](../../docs/usage.md#完整的-java-8-类库)。缺少它们时，JceAES 和 HutoolAES 会分别找不到 `Cipher` 和 `SecretKeySpec`。

AES 固定密钥及单分组模式只用于对照测试。摘要用例单独计数。

### [Excel](ExcelChecks.java)

工作簿用例在 `A1` 写入“番茄”，在 `B1` 写入 42.5，保存并重新打开文件后核对两格。

| 用例 | 操作 | 结果或首个阻塞点 |
|---|---|---|
| PoiXls | Apache POI 5.2.5 HSSF 读写 XLS | 通过 |
| PoiXlsx | Apache POI 5.2.5 XSSF 读写 XLSX | 通过 |
| PoiAddress | POI 解析并还原 `AA42` | 通过 |
| JExcel | JExcelAPI 2.6.12 读写 XLS | 通过 |
| HutoolExcel | Hutool 读写 XLSX | 通过 |

每次工作簿测试还会用 OpenJDK 独立打开 Tomato 生成的文件，核对表名、中文内容和数值。读回失败会使对应用例失败，四次交叉验证不额外计数。
