# Compatibility and limitations

[Tomato](../README.en.md) · [简体中文](compatibility.md) | English

[Frameworks and libraries](#tested-frameworks-and-libraries) · [Limitations](#current-limitations) · [Regression results](testing.en.md#local-regression-results)

## Tested frameworks and libraries

These checks ran on macOS with the Linux Amazon Corretto 8 class libraries on Tomato and OpenJDK 17 as the reference. Spring Boot Web, Spring IoC, MySQL, Netty and Redis checks run separately. One script covers the remaining five groups and their 25 checks. Each scenario links to its test code.

| Scenario | Tested versions | Coverage | Passed |
| --- | --- | --- | ---: |
| [Spring Boot Web](../tests/frameworks/BootChecks.java) | Spring Boot 2.7.18, Spring MVC 5.3.39, Tomcat 9.0.83, Jackson 2.17.2 | HTTP, JSON orders, error handling, caching and shutdown. See [how to run](web.en.md#spring-boot-web). | 13/13 per VM |
| [Spring Boot with Redis](../tests/frameworks/RedisOrderStore.java) | Spring Data Redis 2.7.18 with Jedis 3.9.0 or Lettuce 6.3.2.RELEASE | Both instances run the web checks and share serialized orders and cached results. | 38/38 per configuration |
| [Spring IoC](../tests/spring/SpringProbe.java) | Spring Framework 5.3.39 | Constructor injection, `@Autowired`, `@Configuration`, `@Bean`, singleton and prototype scopes, initialization, and destruction | 13/13 |
| [MySQL JDBC](../tests/frameworks/JdbcChecks.java) | MySQL Connector/J 8.3.0 | TLS, Chinese text, prepared statement parameters, monetary values, dates, nulls, SQL error recovery, connection close, batching and transactions in a temporary table | 13/13 |
| [MyBatis](../tests/frameworks/ItemMapper.xml) | MyBatis 3.5.16 | Mapper proxies, annotation queries, XML `resultMap`, and both branches of `<choose>` | 3/3 |
| [Netty](../tests/frameworks/NettyChecks.java) | Netty 4.1.109.Final | Buffers, codecs, scheduling, multiple connections, client and server echo | 9/9 per mode |
| [Lettuce](../tests/frameworks/LettuceChecks.java) | Lettuce 6.3.2.RELEASE | Strings, hashes, transactions, async commands and reactive reads | 8/8 per mode |
| [Redisson](../tests/frameworks/RedissonChecks.java) | Redisson 3.27.2 | Default codec, maps, atomic counters, lock reentry and contention | 9/9 per mode |
| [Redis](testing.en.md#redis-and-jedis) | Jedis 3.9.0, Redis 8.8.0 | Strings, expiration, hashes, transactions, WATCH, pooling, reconnection and Java object exchange | 16/16 |
| [JSON](../tests/frameworks/JsonChecks.java) | Gson 2.9.0, Jackson 2.17.2, Fastjson2 2.0.53, Hutool 5.8.38 | Serialization and deserialization of objects containing Chinese text, newlines, and integer arrays, plus Jackson streaming | 5/5 |
| [HTTP](../tests/frameworks/NetChecks.java) | Apache HttpClient 4.5.13, HttpCore 4.4.13, OkHttp 3.14.9, Okio 1.17.5, Hutool 5.8.38 | Local GET requests, response parsing, and Chinese response bodies | 5/5 |
| [Files](../tests/frameworks/FileChecks.java) | Apache Commons IO 2.15.0, Okio 1.17.5, Hutool 5.8.38 | UTF-8 reads and writes, file and stream copies, path normalization, and extension extraction | 5/5 |
| [Cryptography and digests](../tests/frameworks/CryptoChecks.java) | Bouncy Castle 1.80, Java 8 JCE, Hutool 5.8.38, Apache Commons Codec 1.16.0 | AES-128 encryption and decryption results and SHA-256 digests | 5/5 |
| [Excel](../tests/frameworks/ExcelChecks.java) | Apache POI 5.2.5, JExcelAPI 2.6.12, Hutool 5.8.38 | XLS and XLSX reads and writes, Chinese and numeric cells, and parsing the `AA42` address | 5/5 |

OpenJDK also reopened four workbooks written by Tomato and checked sheet names, Chinese text, and numeric values. The HTTP tests connect only to `127.0.0.1`. See the [local HTTPS test](runtime.en.md#local-https-test) for TLS handshakes and certificate validation. These results cover only the listed operations. The scripts combine dependencies into a temporary JAR, so a multi-JAR classpath remains untested.

[Run the 25 checks](testing.en.md#rerunning-the-25-framework-checks) · [MySQL JDBC and MyBatis](testing.en.md#mysql-jdbc-and-mybatis) · [Spring IoC](testing.en.md#spring-ioc)

## Current limitations

[Proposed runtime changes](runtime-hardening.md) (in Chinese) document the heap access rules and measurements. Run `./test.sh --only bench-heap` to repeat the experiment. At [loop safepoints](jit.md#循环遇到-gc-怎么办), the JIT identifies references in saved slots. It can resume a single compiled frame directly. For inlined or linked frames, it first reconstructs the Java stack.

Tomato is a learning project for experimenting with Java 8 bytecode. You can launch a main class or an application JAR. **Use small, trusted programs.** A malformed class file can still trigger a Rust panic.

### Bytecode and exceptions

- Unbound native methods throw `UnsatisfiedLinkError`. Legacy `jsr` and `ret` subroutines are unsupported.
- Before publishing a class, the [verifier](../src/classloader/verifier/mod.rs) checks every method body, including methods that never run. It validates instruction boundaries, operand and local types, constructor calls, exception handlers and Java 8 `StackMapTable` entries. A malformed class file can raise `ClassFormatError`. Type or control flow errors raise `VerifyError` with the method and bytecode offset.
- Some reference types are unresolved during verification, especially with custom class loaders. Use trusted programs for experiments. The verifier does not provide a security boundary for untrusted classes.
- [Stack traces](../src/native/java/lang/throwable.rs) include Java frames, source files, and line numbers. Uncaught exceptions go to standard error. Native calls have no separate Java frame.
- Each [interpreter stack](runtime.en.md#recovering-from-a-stack-overflow) has a fixed limit of 1,024 Java frames. Nested stacks for class initialization count separately. The `-Xmx` option controls only the Java heap. There is no `-Xss` option yet.

### Threads and class initialization

Tomato supports thread startup, state queries, daemon threads, child thread exceptions, sleep, wait, notification, interrupts, timed joins, synchronized blocks, and synchronized instance and static methods. Thread groups support queries, inheritance, and explicit selection. Managing all threads in a group is incomplete. Each Java thread has its own stack, resolution caches and [thread-local allocation buffer (TLAB)](../src/runtime/heap.rs) for small objects. Threads can read and write ordinary instance fields and array elements concurrently without taking a global VM lock. Each static field has a separate lock. Support for `java.util.concurrent` remains partial.

The [Java Memory Model implementation](runtime-hardening.md#2-字段可见性和类初始化) covers monitors, thread startup and termination, interrupts, class initialization and field publication. The interpreter uses acquire loads and release stores for ordinary 32-bit and 64-bit numeric instance fields, and sequentially consistent operations for `volatile` and `final` fields of those types. The interpreter and JIT freeze final fields on constructor exit. The [concurrency tests](runtime.en.md#java-memory-model-and-finalization) have yet to run on every target architecture.

Each class tracks its initialization state. The initializing thread can access the class recursively. Other threads that need the same class initialized wait for the result. Unrelated classes can initialize concurrently. The default Full GC pauses all Java workers. See the [runtime guide](runtime.en.md#runtime-organization) and [concurrency tests](../tests/concurrency/ConcurrentProbe.java).

The JDK manages `ThreadLocal` and `InheritableThreadLocal`. [AccessController.doPrivileged](../src/native/native_access.rs) supports `PrivilegedAction` and `PrivilegedExceptionAction`. The latter wraps checked exceptions in `PrivilegedActionException`. Security contexts and general JNI dynamic library loading are unsupported.

### Memory, types, and arrays

[Unsafe](../src/native/sun/misc/unsafe.rs) supports field and array access for all eight primitive types and references. Plain reads and writes can span primitive array elements in native byte order, such as reading a `short` from a `byte[]`. CAS supports aligned `int`, `long`, and reference slots. Off-heap buffers use 32-bit virtual addresses, support allocation, resizing, copying and release, and have a separate capacity limit equal to `-Xmx`. The monitor methods share locks with `synchronized`. Java 8's `defineAnonymousClass` remains unsupported. See the [native inventory and Unsafe tests](testing.en.md#native-inventory-and-unsafe-tests).

[Both collectors](usage.en.md#choosing-a-garbage-collector) reclaim Java heap memory. Classes stay loaded. Collecting stack traces from all threads still requires a global safepoint, even with concurrent GC. The stack scanner follows references in slots, so an unused local can keep an object alive until the slot is overwritten or the method returns. The [collector](runtime.en.md#full-gc) processes weak and phantom references, retains soft references during explicit GC and clears eligible soft references under heap pressure. The Java 8 `ReferenceHandler` enqueues references and runs `Cleaner` callbacks to release unreachable direct buffers. `System.runFinalization()` can help process [finalizers already in the queue](runtime.en.md#java-memory-model-and-finalization).

The same [assignability check](../src/interpreter/instructions/opcode_instanceof.rs) handles `instanceof`, `checkcast`, reflective type checks, and reference array stores. Querying an unloaded interface only reads its class file. Creating a reference array leaves the element class uninitialized. `Array.newInstance` accepts multiple lengths. Dimensions already present in the element type count toward the 255-dimension limit. [ArrayDescriptorTest](../jre/src/tomato/test/ArrayDescriptorTest.java) checks the boundary and verifies that `Class.forName` throws `ClassNotFoundException` for invalid array descriptors.

[`System.arraycopy`](../src/native/java/lang/system.rs) checks types and bounds and handles overlapping copies within an array. Tomato copies elements directly when the component types match. When copying references between different component types, it checks each element and preserves the prefix already copied if an incompatible element appears.

### Standard library coverage

- [File I/O](../src/native/java/io/io.rs) supports ordinary files, directories, shared descriptors, reading, writing, and appending. The JDK creates standard streams and handles encoding through `Charset`, `StreamDecoder`, and `StreamEncoder`. On Unix, `File` and NIO both use the host's `access` permission checks.
- [NIO networking](../src/native/sun/nio/channel.rs) supports TCP loopback listeners, blocking and nonblocking client connections, and scatter/gather I/O. Java 8's `EPollArrayWrapper` uses the host's `poll` to wait for events. [Netty tests](../tests/frameworks/NettyChecks.java) cover both endpoints in the same VM. UDP channels support unicast, including nonblocking receive and selector events. Multicast and UDP scatter/gather I/O remain unsupported.
- [Unix NIO](../src/native/sun/nio/nio.rs) supports local paths, regular file copies, and timestamps. The JDK's `FileChannel` shares descriptors with file streams and supports scatter/gather I/O, seeking, appending, and truncation. Windows NIO, file locks, memory mapping, extended attributes, and directory watching remain unsupported.
- [Compression](../src/native/java/util/zip.rs) covers common DEFLATE streams. [ZipFile](../src/native/java/util/zipfile.rs) supports read-only access. Tests cover UTF-8 names and both stored and compressed entries. The Excel examples use the JDK's `java.awt.Color`. Only headless execution is supported.
- [Sockets](../src/native/java/net/socket.rs) support hostname resolution, TCP connection and read timeouts, common socket options, endpoint queries, and half-close. Threads publish live references for GC before blocking on resolution, connect, accept, read or write. `ServerSocket(int)` still binds only to `127.0.0.1`. Reverse DNS is unsupported. Local HTTPS tests cover both acceptance and rejection of a certificate. Coverage of certificate types, protocols, and cipher suites is incomplete.
- [Reflection](../src/native/java/lang/reflect.rs) exposes superclasses, direct interfaces, declared fields, methods, constructors, and declared exceptions. Read-only queries leave the target class uninitialized. [Reflective operations](../src/native/native_access.rs) cover field and array access, method calls, constructors, primitive widening, and wrapping target exceptions. Nested class information and signature attributes are available. Annotation parsing and generic reflection are incomplete. [Startup properties](../src/native/java/lang/system.rs) set `sun.reflect.inflationThreshold` to `Integer.MAX_VALUE` so the JDK keeps using native reflection entry points without relying on privileged accessors generated by HotSpot.
- [Twenty native `StrictMath` methods](../src/native/java/lang/math.rs) use Rust floating-point operations, with special handling for `pow` edge cases and ties-to-even rounding in `IEEEremainder`. Some functions are checked within a tolerance. Bit-for-bit agreement with JDK 8's fdlibm is not guaranteed.
- `Random` and `ConcurrentHashMap` use the Java 8 implementations directly. Tests cover sequential random streams and concurrent counting. Coverage of parallel streams and concurrent collection operations is incomplete.
- Date and time tests cover `Date`, `Instant`, `Duration`, leap days, and time rollovers. `SimpleDateFormat` has been tested with the Unix epoch in `Asia/Shanghai`. The default time zone comes from `TZ` or the `/etc/localtime` symlink, with UTC as a fallback.
- System properties default to UTF-8 and `en_US`. The Java method `System.getenv()` can read environment variables inherited by the Tomato process.
