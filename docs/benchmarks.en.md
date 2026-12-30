# Benchmarking Tomato

[Tomato](../README.en.md) · [简体中文](benchmarks.md) | English

[Memory](#memory-use-for-one-million-objects) · [GC](#worker-progress-during-gc) · [JIT vs. OpenJDK](#single-threaded-jit-performance-against-openjdk) · [Run benchmarks](#running-the-benchmarks) · [Earlier results](#earlier-interpreter-benchmarks)

Run commands from the project root after the [quick start](../README.en.md#quick-start).

The historical JIT results predate the ARM64 and x86-64 backends. Re-run the benchmarks to measure the current build. See the [local porting results](platforms.md#本地回归) in Chinese.

## Performance overview

### Memory use for one million objects

[Users.java](../tests/benchmark/Users.java) keeps a million `User` instances in one array, calls `System.gc()` and checks every field. With a **32 MiB heap**, revision `9293c523` threw `OutOfMemoryError`. The compact layout produced the expected sum of `3499996500000` in three configurations, using the default interpreter, the regular JIT and the tiered JIT with concurrent GC.

Each `User` holds two `int` fields, one `long` and a reference to a shared string. The ordinary object header shrank from 8 to 4 bytes. The [class loader](../src/classloader/class_loader.rs) places one `int` after the header so the `long` starts at offset 8. This [instance layout](runtime.en.md#runtime-organization) needs no padding. Objects still start on 8-byte boundaries, so other field combinations may leave gaps. Reference array headers shrank from 12 to 8 bytes, matching primitive array headers.

| Metric | Revision `9293c523` | Compact layout | Reduction |
| --- | ---: | ---: | ---: |
| One `User` | 32 B | 24 B | 25% |
| Java heap after Full GC | 34.47 MiB | 26.83 MiB | 22.1% |
| Peak process resident memory (RSS) | 105.59 MiB | 74.61 MiB | 29.3% |

Both versions could finish with `-Xmx512m`, so the table uses that limit. The measurements are medians of five runs per version, alternating release builds on macOS arm64 with the default interpreter and Full GC. Median process CPU time changed from 1.939 s to 1.962 s for this workload.

The table above measures the earlier header change. A separate five-run comparison used the same procedure for revision `dba7db6a` and the [direct reference layout](runtime.en.md#runtime-organization). Both used 24 bytes per `User` and 28,136,440 bytes of Java heap after Full GC. Median peak RSS fell from 70.94 MiB to 60.02 MiB, a **15.4%** reduction. The previous address table used 4 bytes per object. The new bitmap tracks starts with one bit per 8 bytes of heap. Identity hashes and GC metadata still contribute to RSS.

Run the 32 MiB case from the project root. Change the limit to `-Xmx512m` to compare heap usage after Full GC with the table.

```sh
cargo build --locked --release --bin tomato
mkdir -p target/users
javac --release 8 -d target/users tests/benchmark/Users.java
jar cfe target/users.jar Users -C target/users .
./target/release/tomato -Xmx32m -verbose:gc -jar target/users.jar
```

### Execution engine and JAR index memory use

Tomato [allocates resolution caches on demand](../src/classfile/class.rs). Stack frames for the same method share its body. Threads reading the same JAR [share a read-only directory index](../src/classloader/zip_reader.rs) while keeping separate read positions and buffers.

The Spring Boot 2.7.18 [BootChecks](../tests/frameworks/BootChecks.java) sample ran on macOS arm64 with `-Xjit-tiered -Xmx128m`. After one warmup per build, the two builds alternated for six launches each. The table shows medians. Peak RSS measures resident memory for the entire process.

| Metric | Before (`1ebbf6f1`) | After (`2eb41a1b`) |
| --- | ---: | ---: |
| Peak RSS | 408.77 MiB | 305.59 MiB |
| Startup time reported by Spring Boot | 3.928 s | 3.899 s |

Peak RSS fell **25.2%** for this sample. Startup time was about the same. See the [separate RuoYi measurements](web.en.md#startup-and-the-first-captcha) for startup and request latency.

### Worker progress during GC

```sh
./test.sh --only concurrent-gc bench-gc
```

The first group checks correctness. The second runs [the same Java program](../tests/concurrency/GcLatency.java) with each collector. It keeps 120,000 `int[1]` arrays alive on a 32 MiB heap. The main thread calls `System.gc()` 20 times while a worker records the longest gap between successive calls to `System.nanoTime()`.

| Metric (median of five runs) | Full GC | Concurrent GC |
| --- | ---: | ---: |
| Longest gap between worker samples per run | 2.728 ms | 0.032 ms |
| Observation window for 20 collections | 51.140 ms | 18.946 ms |

The [script](../tests/concurrency/run.py) warmed up each collector once and alternated launch order on macOS arm64 with a release build and `-Xjit-tiered -Xjit-threshold=32`. Sample gaps include OS scheduling and clock overhead. They cannot establish a GC pause bound or predict HTTP latency.

**Concurrent collection has a cost.** In a separate run of the 10 [general benchmarks](../tests/benchmark/Compare.java) including [Gson](../tests/benchmark/GsonBench.java), only the collector changed. Both modes used the same bytecode and `-Xjit-tiered -Xmx64m`. We alternated launch order across seven processes per collector. Each process took seven samples. The table shows four cases in microseconds per batch, using the median of the seven process medians.

| Work per batch | Full GC | Concurrent GC | Time change |
| --- | ---: | ---: | ---: |
| 100,000 arithmetic steps | 96.57 | 96.68 | +0.11% |
| Allocate 10,000 objects and read fields | 225.13 | 268.34 | +19.19% |
| Append 500 records with `StringBuilder` and hash the result | 62.13 | 59.94 | −3.51% |
| Parse 20 JSON objects with Gson | 92.20 | 108.55 | +17.73% |

With concurrent GC, the seven Gson process medians ranged from 96.81 to 212.85 µs. One allocation run reached 1,056.63 µs. For allocation-heavy workloads, measure both worker delays and the time to finish a fixed amount of work.

### Single-threaded JIT performance against OpenJDK

**Checksums matched across all 54 cases in the earlier comparison.** These figures exclude the four field write and update cases added later to [AccessCost](../tests/benchmark/AccessCost.java). The geometric mean of the per-case Tomato to OpenJDK time ratios was **10.51×** for the regular JIT and **10.37×** for the tiered JIT. The geometric mean of tiered JIT batch times was effectively unchanged, down 0.03% from the previous standard run saved before the concurrent collector was added. Both runs used the default Full GC.

The table shows 18 cases in **microseconds per batch**. Lower is better. The last column divides tiered JIT time by OpenJDK time before rounding. Each collection benchmark uses one thread, including the `ConcurrentHashMap` cases.

| Work per batch | `-Xjit` | `-Xjit-tiered` | OpenJDK 17 | Tiered JIT / JDK |
| --- | ---: | ---: | ---: | ---: |
| `ArrayList` iteration | 8.45 | 9.11 | 2.95 | 3.09× |
| `ArrayList.get`, shuffled indices | 20.77 | 22.19 | 3.00 | 7.40× |
| `ArrayList.add` with growth | 46.07 | 50.60 | 5.17 | 9.80× |
| `HashMap.put`, 4,096 integer keys | 301.07 | 241.03 | 28.01 | 8.61× |
| 100,000 arithmetic steps | 102.48 | 96.36 | 48.34 | 1.99× |
| 100,000 static calls | 98.53 | 95.37 | 48.93 | 1.95× |
| Recursive `fib(20)` | 40.94 | 40.57 | 8.75 | 4.64× |
| Sum 65,536 integers | 34.45 | 34.57 | 15.66 | 2.21× |
| Copy 65,536 integers in 64 chunks | 16.41 | 15.39 | 4.84 | 3.18× |
| Copy, sort and hash 2,048 integers | 71.47 | 72.41 | 18.57 | 3.90× |
| Allocate 10,000 objects and read fields | 225.96 | 227.35 | 38.41 | 5.92× |
| Append 500 records with `StringBuilder` and hash the result | 39.17 | 58.59 | 4.56 | 12.85× |
| Parse 20 JSON objects with Gson | 90.06 | 93.32 | 7.60 | 12.28× |
| 4,096 `HashMap.get` calls with 1,024 string keys | 118.48 | 112.73 | 6.03 | 18.68× |
| `HashMap.get`, 4,096 distinct string keys | 108.42 | 106.80 | 8.36 | 12.78× |
| Custom linked lookup `find4096` | 44.06 | 50.71 | 3.87 | 13.12× |
| `HashMap.put`, 4,096 distinct string keys with growth | 336.18 | 322.37 | 29.59 | 10.89× |
| `ConcurrentHashMap.put`, 4,096 integer keys | 4000.19 | 3745.62 | 87.15 | 42.98× |

The [tiered JIT](usage.en.md#running-with-the-jit) took about 20% less time than the regular JIT for `HashMap.put` with integer keys and about 50% more for string building. These figures cover warmed-up execution. See the [RuoYi measurements](web.en.md#startup-and-the-first-captcha) for startup and first-request latency.

### Running the benchmarks

This command builds a release binary and measures basic operations, GC latency, concurrent updates and five groups of single-threaded tasks. Install Gson 2.9.0 locally to include the JSON case or append `--download` to fetch missing dependencies.

```sh
./test.sh --only bench-basic bench-gc bench-concurrency bench \
  bench-hashmap bench-access bench-generic bench-collections
```

The [comparison script](../tests/benchmark/compare.py) runs the same Java 8 bytecode with a 64 MiB heap. Tomato uses Java 8 libraries and OpenJDK 17.0.19 uses its own libraries. Launch order rotates across Tomato's interpreter, regular JIT and tiered JIT, and OpenJDK's interpreter and default mode. For each case and mode the script launches three processes. Each warms up for at least 350 ms and takes seven samples. The result is the median of the three process medians.

- The 10 [general cases](../tests/benchmark/Compare.java) cover arithmetic, calls, recursion, arrays, objects, strings, collections and [Gson parsing](../tests/benchmark/GsonBench.java).
- The [string-key HashMap suite](../tests/benchmark/HashMapBench.java) measures 4,096 lookups, inserts with default or preset capacity, and replacements in separate batches. Keys have cached hashes and values are preboxed. Timing includes initial bucket allocation. Readback checks follow the timed section.
- The [access benchmark](../tests/benchmark/AccessCost.java) compares local, field, getter and array reads, plus ordinary and `volatile` field updates. [Custom classes](../tests/benchmark/GenericBench.java) exercise linked lookups, buffer writes and interface calls.
- Run `python3 -B tests/benchmark/compare.py --tiered --heap-paths` to measure [array operations](../tests/benchmark/HeapPaths.java) separately. Each batch runs 1,024 iterations of mixed array access, allocation and storage of `int[]` or `Object[]` arrays, or 65-byte copies. The benchmark verifies array contents after timing.
- Run `python3 -B tests/benchmark/compare.py --tiered --concurrent-paths` for [single-threaded concurrent collection primitives](../tests/benchmark/ConcurrentPaths.java). Each batch has 4,096 iterations. Startup is reported in ms and other measurements in ns per iteration. Each `cas_tab_pair` clears and restores a slot with two successful CAS operations. `mark_moved` stores a subclass marker. `transfer` models a single-node bucket migration with a separate array for markers. Both `put_sized` and `put_grow` include construction, sequential keys and the final size check. Use `--collections ConcurrentHashMap` for shuffled keys. These timings exclude thread contention.
- Run `python3 -B tests/benchmark/compare.py --tiered --byte-io` to measure [byte transfers](../tests/benchmark/ByteTransfers.java). Each task computes CRC32 over 65,537 bytes or writes that range to a temporary file and reads it back at a different offset. Timings include opening and closing the file. The benchmark does not force a disk flush, so file system caching affects the results.
- The [collections suite](../tests/benchmark/CollectionsBench.java) covers 33 operations on 14 implementations. Each runs in a separate JVM with 4,096 preboxed integers. Inserts include resizing, half the set queries hit, and each queue batch includes 4,096 enqueues and 4,096 dequeues.

For `ArrayList` alone, run `python3 -B tests/benchmark/compare.py --tiered --collections ArrayList`. The `TomatoJIT` and `TieredJIT` columns show the regular and tiered JITs. Multiply the reported milliseconds by 1,000 for microseconds. Raw samples go to `target/benchmark*-tiered.csv`. To compare builds, run each saved binary with `--tomato` and copy the CSV files after each run to avoid overwriting them. See [earlier benchmarks](#earlier-interpreter-benchmarks) for interpreter results.

## Earlier interpreter benchmarks

Between `4fd3a095` and `ea518743`, Tomato achieved a **2.23× geometric mean speedup** over ten single-threaded workloads. Array copying improved by 13.33×. Excluding that workload, the geometric mean speedup was **1.83×** over the other nine. Startup is measured separately.

### Tomato and OpenJDK

These results come from one benchmark series on macOS 26.2 (arm64). Tomato used a Rust 1.96.0 release build and Java 8 libraries. OpenJDK 17.0.19 used its own libraries. All modes ran the same Java 8 bytecode with `-Xmx64m` and produced identical results.

Times are **milliseconds per complete workload**. Lower is better. The earlier Tomato numbers come from the initial run. The later Tomato build and both OpenJDK modes were measured together in a follow-up run. Speedup divides the earlier time by the later time using unrounded values. A value below 1 means the newer build took longer.

| Workload | Tomato before | Tomato after | Speedup | OpenJDK `-Xint` | OpenJDK default |
| --- | ---: | ---: | ---: | ---: | ---: |
| 100,000 integer operations | 5.0380 | 4.6752 | 1.08× | 0.4411 | 0.0460 |
| 100,000 static method calls | 38.6127 | 12.6814 | 3.04× | 1.2375 | 0.0460 |
| Recursive `fib(20)` | 6.8742 | 2.4062 | 2.86× | 0.2618 | 0.0086 |
| Sum 65,536 integers | 4.5203 | 4.6508 | 0.97× | 0.2695 | 0.0151 |
| Copy 65,536 integers in 64 batches | 0.3310 | 0.0248 | 13.33× | 0.0144 | 0.0047 |
| Copy, sort, and hash 2,048 integers | 2.6555 | 2.7059 | 0.98× | 0.2639 | 0.0184 |
| Allocate 10,000 objects and read fields | 14.8487 | 5.5806 | 2.66× | 0.3242 | 0.0382 |
| 4,096 `HashMap.get` lookups | 11.8766 | 5.1945 | 2.29× | 0.3519 | 0.0061 |
| Append 500 groups of values with `StringBuilder` | 5.4245 | 2.5190 | 2.15× | 0.2416 | 0.0045 |
| Parse 20 JSON objects with Gson | 4.9950 | 2.5884 | 1.93× | 0.2199 | 0.0073 |
| Start an empty program and exit | 48.8105 | 47.9492 | 1.02× | 23.5318 | 23.5964 |

A second run alternated the two Tomato versions to check for measurement noise. The geometric mean speedup was **2.26×**. Summing an array was still 2.4% slower, while sorting was 0.9% faster. Neither workload showed a consistent speedup.

Why did copying 65,536 integers improve so much while summing them barely changed? After checking types and bounds, [`System.arraycopy`](../src/native/java/lang/system.rs) can copy a whole block of primitive data. Summing still executes individual array loads, additions, and loop branches. Static calls and recursion benefit from [method resolution caching and frame buffer reuse](runtime.en.md#does-every-call-look-up-a-method-by-name).

Across the same ten workloads, the newer Tomato build took **9.95× as long as OpenJDK in interpreter-only mode** (`-Xint`) and **184.68× as long as OpenJDK in default mode**, using geometric means. The JIT can inline methods and eliminate some computations. These ratios describe the ten workloads in the table and cannot predict web service throughput.

### Reproducing the comparison

Follow the [quick start](../README.en.md#quick-start) to prepare the runtime in `bin/`. Run the [comparison script](../tests/benchmark/compare.py) from the project root. It builds the current Tomato version, compiles the benchmark once with `javac --release 8`, and runs it on Tomato and both OpenJDK modes.

```sh
# Measure startup and the nine core workloads
python3 tests/benchmark/compare.py

# Run every workload in the table with a local copy of Gson 2.9.0
python3 tests/benchmark/compare.py --gson "$HOME/.m2/repository/com/google/code/gson/gson/2.9.0/gson-2.9.0.jar"
```

The [core workloads](../tests/benchmark/Compare.java) and [Gson workload](../tests/benchmark/GsonBench.java) each warm up for at least 350 ms before seven measurement rounds. Each round repeats the complete workload for at least 20 ms and divides elapsed time by the number of completions. Each mode runs in three processes. The script takes the median within each process and then the median of those three medians. The `startup` measurement runs from process creation to exit of an empty main program. The script warms up once and reports the median of nine runs.

The `vs Xint` and `vs JIT` columns divide Tomato's elapsed time by the respective OpenJDK time. Each run overwrites `target/benchmark.csv`. Save a copy before comparing versions.

The older commit `4fd3a095` predates the comparison script. To reproduce the earlier measurements, check it out in a separate directory, copy `tests/benchmark/` from `ea518743` and the same `bin/` runtime into it, then run the commands from that checkout. The script recompiles the Rust source in its working directory.

### Quick per-iteration measurements

```sh
python3 tests/benchmark/run.py
```

The [benchmark script](../tests/benchmark/run.py) builds a release binary by default. Use `--tomato bin/tomato` to select an existing one. The [Java benchmark](../tests/benchmark/Benchmark.java) measures integer arithmetic, static calls, and object allocation with field reads. Each workload warms up once, then runs five samples of 20,000 iterations. The result is the median in **nanoseconds per iteration**. For more samples, try `--rounds 100000 --samples 7`.
