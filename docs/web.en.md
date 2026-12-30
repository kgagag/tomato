# Running Spring Boot and RuoYi on Tomato

[Tomato](../README.en.md) · [简体中文](web.md) | English

[Spring Boot demo](#spring-boot-web) · [Redis](#spring-boot-with-redis) · [Start RuoYi](#run-the-original-executable-jar) · [One-hour test](#one-hour-ruoyi-stability-test)

## Spring Boot Web

[BootChecks.java](../tests/frameworks/BootChecks.java) uses `@SpringBootApplication` to start embedded Tomcat 9.0.83. Spring MVC 5.3.39 calls this method with a parameter from the HTTP request.

```java
@GetMapping("/hello")
public String hello(@RequestParam("name") String name) {
    return "Hello " + name;
}
```

### Automated check

The macOS setup uses JDK 17, Maven, Rust, Python 3, and curl. Replace the path on the first line with the directory containing your extracted [Linux JDK 8 or JRE 8](usage.en.md#using-a-full-java-8-runtime). Skip that line if you have already installed the libraries.

```sh
TOMATO_JAVA8_HOME=/path/to/jdk8 ./build.sh
cargo build --release --locked --bin tomato
python3 -B tests/frameworks/boot.py --download
python3 -B tests/frameworks/boot.py --nested --download
```

[boot.py](../tests/frameworks/boot.py) fetches missing dependencies from Maven Central and packages the application, its dependencies, and a merged `META-INF/spring.factories` into one temporary JAR. With `--nested`, the script keeps each library intact and packages the official Boot 2.7.18 launcher. It runs the same JAR on OpenJDK and then on Tomato, each with a 128 MiB heap limit. Omit `--download` once the dependencies are cached.

For 100 consecutive cold starts, run `python3 -B tests/frameworks/boot.py --nested --cold-starts 100`. The script checks OpenJDK once, then starts a fresh Tomato process with tiered JIT for each run. All 100 Tomato processes shut down cleanly in the local run, and all 1,200 HTTP responses matched expectations.

The default run uses an in-memory store and cache. A Python client sends 12 requests to each instance and checks shutdown. The [order controller](../tests/frameworks/OrderController.java) exercises Jackson JSON binding, service injection, path variables and `@RestControllerAdvice`. Two reads of one order should enter the service method only once with `@Cacheable`. After deletion, `@CacheEvict` clears the entry and another read must return 404.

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

### Spring Boot with Redis

Install `redis-server` and run the following command to start an isolated Redis instance on loopback with persistence disabled.

```sh
python3 -B tests/frameworks/boot.py --redis --download
./test.sh --only lettuce redisson boot-nested-lettuce --download
```

The script starts both Spring Boot instances with the `redis` profile. The first command uses Jedis. The second runs both standalone client suites and tests a nested Spring Boot JAR with Lettuce. Both Boot configurations use Spring Data Redis 2.7.18. [RedisOrderStore](../tests/frameworks/RedisOrderStore.java) uses `StringRedisTemplate` to allocate IDs and `RedisTemplate` to store serializable orders. Each instance runs 13 checks. Another 12 checks verify bidirectional order exchange, shared cache hits and eviction across the two processes. The script shuts down all three services on exit.

### Trying it in a browser or with curl

The automated check deletes its temporary JAR. To keep a copy for manual testing, run the same packaging code from the project root. Rebuild the JAR after changing the example.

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

The server listens only on `127.0.0.1`. If the console prints `PORT=58933`, run the following command in another terminal or paste the URL into your browser. Substitute the actual port from your console.

```sh
curl -i 'http://127.0.0.1:58933/hello?name=Tomato'
curl -i -H 'Content-Type: application/json' -d '{"product":"Tomato","quantity":3}' 'http://127.0.0.1:58933/orders'
curl -i 'http://127.0.0.1:58933/orders/1'
curl -i 'http://127.0.0.1:58933/orders/1'
curl -i 'http://127.0.0.1:58933/orders/reads'
```

On a fresh instance, the first order has ID `1`. After two lookups, the last command should return `{"reads":1}`. Press Enter in the server terminal to stop Tomcat. The message `tomato/test/BootClose passed` confirms that the application context closed.

### How a request reaches the controller

1. Tomcat accepts a connection through `ServerSocketChannel`. [Tomato's NIO implementation](../src/native/sun/nio/channel.rs) waits for network events with the host's `poll`. Before waiting, the thread publishes its live references for GC. Other Java threads can keep running.
2. Tomcat parses the request and hands it to Spring MVC's `DispatcherServlet`. Spring MVC matches `/hello` and passes the `name` query parameter to `hello()`.
3. Tomato executes the method's bytecode and returns a string. Spring MVC writes it to the response, and Tomcat sends it to the client over the network channel.

**Known limitations.** Two intermittent startup failures have been observed with flat JARs, one involving [lock contention during class initialization](compatibility.en.md#current-limitations) in `SimpleFormatter` and one involving `ZoneInfoFile`. The latter did not recur in eight cold starts. Its cause is unconfirmed.

## RuoYi support

Tomato has started `RuoYiApplication` from [RuoYi 4.8.4](https://github.com/yangzongzhuan/RuoYi/tree/cb0a9123cb9a95ea0dc2755387b111e34b0ad905) on the `springboot2` branch. Spring initialized Shiro, MyBatis, and Druid and connected to a local MySQL instance. Embedded Tomcat in the original nested JAR served the login form at `GET /login` on port 8090 with HTTP 200.

Three additional checks passed on both Tomato and OpenJDK 17 using identical Java 8 bytecode.

| Method or class | What the test checks |
| --- | --- |
| `SysMenuServiceImpl.getChildPerms()` | Four shuffled menu entries form a three-level tree with the expected sibling order. |
| `SysUser.isAdmin()` | User ID 1 returns `true` and ID 2 returns `false`. |
| `AjaxResult` | Success, warning, and error statuses are correct. A successful response preserves the menu tree in `data`. |

### Run the original executable JAR

Install the [full Java 8 runtime](usage.en.md#using-a-full-java-8-runtime) and build the release binary. For the local demo, build RuoYi with Maven, initialize its database and keep the data source properties in a private file. Run the setup once in the Tomato project root. Skip it if the link and the `ruoyi-admin.jar.d/` directory already exist.

```sh
ln -s ../RuoYi/ruoyi-admin/target/ruoyi-admin.jar ruoyi-admin.jar
python3 -B tests/frameworks/ruoyi.py ruoyi-admin.jar --local-config ../RuoYi/.local/local.properties
```

Choose a launch mode.

```sh
./bin/tomato -Xmx512m -jar ruoyi-admin.jar
./bin/tomato -Xjit -Xmx512m -jar ruoyi-admin.jar
./bin/tomato -Xjit-startup -Xmx512m -jar ruoyi-admin.jar
./bin/tomato -Xjit-tiered -Xmx512m -jar ruoyi-admin.jar
```

To try [concurrent GC](usage.en.md#choosing-a-garbage-collector) with RuoYi, run `./bin/tomato -Xjit-tiered -Xgc:concurrent -Xmx512m -verbose:gc -jar ruoyi-admin.jar`. The [first CAPTCHA measurements](#startup-and-the-first-captcha) used the first tiered JIT with Full GC.

Open the [login page](http://127.0.0.1:8090/login) after `若依启动成功` appears in the log. In local tests the demo account signed in with a CAPTCHA and opened the home, user, role and department pages. With “Remember me” enabled, the same account could reopen the home page after the session cookie was removed. Read-only list queries passed for users, roles, departments and menus. These tests cover selected routes.

The [setup script](../tests/frameworks/ruoyi.py) leaves the original JAR intact. It creates a directory next to the JAR for the loopback port, log path, in-memory Ehcache settings and a [CAPTCHA controller](../tests/frameworks/ruoyi/TomatoCaptchaController.java). The host JDK generates glyphs during setup. Tomato renders the PNG at runtime, while RuoYi and Shiro handle the challenge and validation. The adapter is for local demos. Native AWT drawing remains incomplete.

While the service is running, use `python3 -B tests/frameworks/ruoyi/check.py --port 8090` to check the image format, refreshes and caching without submitting the login form.

### One-hour RuoYi stability test

A single Tomato process ran RuoYi 4.8.4 for one hour. **All 42,041 requests passed HTTP status and application-level checks.** The test covered login and queries for users, roles, departments, menus and notices. The client read each test notice back after creating and updating it, then verified that it was gone after deletion. The database recorded 116 inserts, 116 updates and 116 deletions for notices. No test notices remained.

Tomato, a dedicated MySQL 9.6 instance and the load generator ran on the same ARM64 Mac. Tomato used `-Xjit-tiered -Xgc:concurrent -Xmx512m`. The database held RuoYi sample data. Only the temporary instance had the login CAPTCHA disabled. The hour started after startup and warm-up.

| Minutes | Sessions | Peak requests in flight | Requests | P50 | P99 | Heap after last GC in phase |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 0–15 | 10 | 4 | 4,521 | 43 ms | 83 ms | 153.5 MiB |
| 15–30 | 25 | 10 | 11,121 | 43 ms | 288 ms | 159.8 MiB |
| 30–45 | 50 | 21 | 21,892 | 40 ms | 542 ms | 170.6 MiB |
| 45–60 | 10 | 5 | 4,507 | 48 ms | 93 ms | 156.6 MiB |

Each session logged in separately with the same test account and waited 1.35 to 2.65 seconds after each query or full write cycle. Latency includes client-side response validation. When the load returned to 10 sessions, P99 fell from 542 ms to 93 ms. Tomato completed 53 concurrent GC cycles. Sampled process RSS peaked at 1.47 GiB.

**Slow requests clustered just before concurrent GC finished.** During the 50-session phase, 282 requests took over 500 ms. Of those, 259 (91.8%) started in the two seconds before a GC completion log entry, timed using the log file's modification time. This correlation alone cannot establish the cause of the delays or the duration of any GC pause. The single-host test did not measure peak throughput, long-term stability or recovery from failures.

### Startup and the first CAPTCHA

[Early measurements of the tiered JIT](jit-redesign.md#第一版实测) used the same RuoYi JAR and a 512 MiB heap limit on macOS arm64. Each column records a single process launch from that experiment.

| Stage | Earlier `-Xjit-startup` | First `-Xjit-tiered` build |
| --- | ---: | ---: |
| Launch to startup confirmation | 51.01 s | 35.85 s |
| Login page request | 1.74 s | 1.25 s |
| First CAPTCHA request | 47.54 s | 27.81 s |
| Total from launch to first CAPTCHA | 100.29 s | 64.91 s |

Why did the first CAPTCHA take so long? In the tiered run, `request.getSession()` alone took 27.75 seconds. Creating the first session triggered Yauaa to load its browser identification rules. Once the process had loaded those rules, the next three CAPTCHA requests in fresh sessions took 30, 17 and 29 ms.

With port 8090 free, run `python3 -B tests/frameworks/ruoyi/startup.py --mode Xjit-tiered`. The [startup script](../tests/frameworks/ruoyi/startup.py) launches a new process, times startup, the login page, the first CAPTCHA and a refresh within the same session, then stops that process. Measuring `getSession()` separately requires additional instrumentation.
