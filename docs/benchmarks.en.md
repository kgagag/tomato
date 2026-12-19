# Benchmarking Tomato

[Tomato](../README.en.md) · [简体中文](benchmarks.md) | English

Run commands from the project root after the [quick start](../README.en.md#quick-start).

## Benchmarks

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

Why did copying 65,536 integers improve so much while summing them barely changed? After checking types and bounds, [`System.arraycopy`](../src/native/native_system.rs) can copy a whole block of primitive data. Summing still executes individual array loads, additions, and loop branches. Static calls and recursion benefit from [method resolution caching and frame buffer reuse](runtime.en.md#does-every-call-look-up-a-method-by-name).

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
