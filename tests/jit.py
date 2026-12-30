"""Compare Java 8 results and require actual compiled entries, including one-shot OSR."""
import argparse
import difflib
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "tests/jit/JitProbe.java"


def check_stats(stderr):
    reports = re.findall(r"^\[jit-stats\] (snapshot|final) (.*)$", stderr, re.M)
    if not reports or reports[-1][0] != "final":
        raise SystemExit("Missing final JIT statistics")
    for phase, line in reports:
        counts = {k: int(v) for k, v in re.findall(r"(\w+)=(\d+)(?= |$)", line)}
        total = sum(counts[k] for k in ("returns", "loop_ends", "budget", "fallbacks"))
        if counts["executions"] != total:
            raise SystemExit(f"JIT exits counted incorrectly: {phase} {line}")
    return counts


def check_deep_calls(stderr):
    if "executed method ExceptionProbe.deep(" not in stderr or not re.search(
            r"executed method ExceptionProbe\.level7\(.* exit=return", stderr):
        raise SystemExit("Expected separate compiled entries for deep and level7")
    misses = re.findall(r"fallback count=(\d+) \w+ invokestatic ExceptionProbe\.(?:deep|level\d+)\(", stderr)
    if sum(map(int, misses)) > 1:
        raise SystemExit("Repeated fallback at the inlining limit")
    if "count=1 guard idiv ExceptionProbe.level7(" not in stderr:
        raise SystemExit("Expected one division fallback in the linked method")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=ROOT / "bin/tomato")
    parser.add_argument("--concurrent-gc", action="store_true")
    parser.add_argument("--large-heap", action="store_true", help="test sparse allocations above 16 GiB")
    options = parser.parse_args()
    vm = options.tomato.resolve()
    concurrent = options.concurrent_gc
    large_heap = options.large_heap
    gc_label = "[Concurrent GC #" if concurrent else "[Full GC #"
    with tempfile.TemporaryDirectory() as temp:
        jar = Path(temp) / "probe.jar"
        # Generate two method bodies on either side of the tiered bytecode limit.
        large = Path(temp) / "LargeMethodProbe.java"
        large.write_text("""
            public class LargeMethodProbe {
                static int large(int x) { %s return x; }
                static int oversized(int x) { %s return x; }
                static int caller(int x) { return large(x) + 7; }
                public static synchronized void main(String[] args) {
                    int sum = 0;
                    for (int i = 0; i < 80; i++) sum += caller(i) + oversized(i);
                    System.out.println(sum);
                }
            }
        """ % ("x++;" * 800, "x++;" * 1500), encoding="utf-8")
        subprocess.run(["javac", "--release", "8", "-encoding", "UTF-8", "-d", temp, SOURCE, large,
                        SOURCE.with_name("OpcodeProbe.java"),
                        SOURCE.with_name("LibraryProbe.java"), SOURCE.with_name("GenericProbe.java"),
                        SOURCE.with_name("CacheProbe.java"), SOURCE.with_name("HeapProbe.java"),
                        SOURCE.with_name("AllocationProbe.java"), SOURCE.with_name("BranchProbe.java"),
                        SOURCE.with_name("RecursionProbe.java"), SOURCE.with_name("CallProbe.java"),
                        SOURCE.with_name("OptimizationProbe.java"), SOURCE.with_name("InitProbe.java"),
                        SOURCE.with_name("RetryProbe.java"), SOURCE.with_name("SafepointProbe.java"),
                        SOURCE.with_name("DirectCallProbe.java"), SOURCE.with_name("ExceptionProbe.java"),
                        SOURCE.with_name("VirtualProbe.java"), SOURCE.with_name("ConcatProbe.java"),
                        SOURCE.with_name("DirectConcatProbe.java"), SOURCE.with_name("RelocationProbe.java"),
                        SOURCE.with_name("TieredProbe.java"), SOURCE.with_name("GuardProbe.java"),
                        SOURCE.with_name("CollectionProbe.java"), SOURCE.with_name("ArrayTypeProbe.java"),
                        SOURCE.with_name("IntrinsicProbe.java"), SOURCE.with_name("ObjectFillProbe.java")], check=True)
        classes = sorted(p.name for p in Path(temp).glob("*.class"))
        subprocess.run(["jar", "cfe", jar, "JitProbe", *classes], cwd=temp, check=True)

        def run(*args, program_args=()):
            if args[0] == vm and concurrent:
                args = (vm, "-Xgc:concurrent", *args[1:])
            result = subprocess.run([*args, "-jar", jar, *program_args], cwd=ROOT, timeout=90,
                                    capture_output=True, text=True)
            if result.returncode:
                raise SystemExit(result.stderr)
            return result

        expected = run("java", "-Xint").stdout
        interp = run(vm, "-Xjit", "-Xint", "-Xjit-stats", "-verbose:jit", "-Xmx2m")
        jit = run(vm, "-Xjit", "-Xjit-threshold=2", "-verbose:jit", "-verbose:gc", "-Xmx2m")
        stats = run(vm, "-Xjit", "-Xjit-threshold=2", "-Xjit-stats=5000", "-verbose:jit", "-Xmx2m")
        for name, result in [("interpreter", interp), ("JIT", jit), ("JIT stats", stats)]:
            if not expected or result.stdout != expected:
                raise SystemExit("".join(difflib.unified_diff(
                    expected.splitlines(True), result.stdout.splitlines(True), "OpenJDK", name)))
        if "[jit]" in interp.stderr:
            raise SystemExit("-Xint did not disable the JIT")
        if "[jit-stats]" in interp.stderr or "[jit-stats]" in jit.stderr:
            raise SystemExit("JIT stats must be opt-in")
        counts = check_stats(stats.stderr)
        snapshots = re.findall(r"\[jit-stats\] snapshot .* executions=(\d+)", stats.stderr)
        if not snapshots or list(map(int, snapshots)) != list(range(5000, counts["executions"] + 1, 5000)):
            raise SystemExit(f"Unexpected cumulative snapshots: {snapshots}")
        if not counts["loop_ends"] or not re.search(r"safepoints polls=[1-9]", stats.stderr):
            raise SystemExit("Expected compiled polling and completed loops")
        for detail in ("rejected synchronized JitProbe.locked", "executed method JitProbe.caught",
                       "guard idiv GenericProbe$Scale.divide(II)I pc=", "guard iastore HeapProbe.nested",
                       "unsupported invokevirtual", "JitProbe.once(I)V loop="):
            if detail not in stats.stderr:
                raise SystemExit(f"Missing JIT stats: {detail}")
        final = stats.stderr.split("[jit-stats] final ")[-1]
        for label, key in [("hot", "executions"), ("returned", "returns"),
                           ("opcode", "fallbacks"), ("fallback", "fallbacks")]:
            values = re.findall(rf"\[jit-stats\] {label} count=(\d+)", final)
            if sum(map(int, values)) != counts[key]:
                raise SystemExit(f"Incorrect JIT totals for {label}")
        print("JIT stats passed, snapshots, inline fallback locations and exit counts verified")
        if gc_label not in jit.stderr:
            raise SystemExit("Expected GC with the small test heap")
        hits = re.findall(r"\[jit\] executed (method|loop) JitProbe\.(\w+)\(", jit.stderr)
        for name in ("step fold nested dense sparse shifts wide divide copy bytes arrays "
                     "floating casts choose").split():
            if hits.count(("method", name)) != 1:
                raise SystemExit(f"Expected a single compiled entry for {name}, saw {hits}")
        if ("loop", "once") not in hits or any(
                ("method", m) in hits for m in ("once", "locked", "main")):
            raise SystemExit(f"Unexpected loop or fallback behavior: {hits}")
        library = re.findall(r"\[jit\] executed method LibraryProbe\.(\w+)\(", jit.stderr)
        for name in ("sum", "lookup", "append", "scan", "unit"):
            if library.count(name) != 1:
                raise SystemExit(f"Expected compiled LibraryProbe.{name}, saw {library}")
        generic = re.findall(r"\[jit\] executed method GenericProbe\.(\w+)\(.* exit=return", jit.stderr)
        for name in ("transform", "query", "emit", "transfer", "bits"):
            if generic.count(name) != 1:
                raise SystemExit(f"Expected compiled return for GenericProbe.{name}, saw {generic}")
        heap = re.findall(r"\[jit\] executed method HeapProbe\.(\w+)\(.* exit=return", jit.stderr)
        for name in ("fields", "nested", "copyAndRead"):
            if heap.count(name) != 1:
                raise SystemExit(f"Expected compiled return for HeapProbe.{name}, saw {heap}")
        print(f"JitProbe passed, {len(expected.splitlines())} outputs matched, "
              f"{len(hits) + len(library) + len(generic) + len(heap)} compiled entries executed")

        subprocess.run(["jar", "cfe", jar, "SafepointProbe", *classes], cwd=temp, check=True)
        for args in ((), ("direct",), ("nested",), ("osr",), ("arrays",)):
            expected = run("java", "-Xint", program_args=args).stdout
            for mode in (("-Xjit",), ("-Xjit-tiered", "-Xjit-sync"), ("-Xjit-tiered",)):
                result = run(vm, *mode, "-Xjit-threshold=3", "-Xjit-stats", "-Xmx8m",
                             "-verbose:gc", program_args=args)
                if result.stdout != expected:
                    raise SystemExit(f"SafepointProbe output mismatch: {mode} {args}")
                counts = check_stats(result.stderr)
                report = re.search(r"safepoints polls=(\d+) resumed=(\d+) deoptimized=(\d+)", result.stderr)
                if not report:
                    raise SystemExit("Missing safepoint statistics")
                polls, resumed, deoptimized = map(int, report.groups())
                if not args:
                    if polls < 2 or (mode == ("-Xjit",) and counts["budget"]):
                        raise SystemExit("A long loop without requests should keep running in machine code")
                elif gc_label not in result.stderr or not resumed:
                    raise SystemExit(f"No compiled resumption after GC: {mode} {args}")
                elif args == ("nested",) and mode == ("-Xjit",) and not deoptimized:
                    raise SystemExit("Missing nested frame recovery at a safepoint")
        print("SafepointProbe passed, long loops, GC roots, thread dumps and nested recovery verified")

        subprocess.run(["jar", "cfe", jar, "AllocationProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint")
        alloc = run(vm, "-Xjit", "-Xjit-threshold=3", "-Xmx2m", "-verbose:gc", "-verbose:jit", "-Xjit-stats")
        if run(vm, "-Xint", "-Xmx2m").stdout != expected.stdout:
            raise SystemExit("AllocationProbe interpreter output mismatch")
        if alloc.stdout != expected.stdout or gc_label not in alloc.stderr:
            raise SystemExit(f"AllocationProbe output or GC mismatch: {alloc.stdout!r}")
        for name in ("literal", "arrayLiteral", "dispatch", "virtual", "boxes", "rows", "store", "pressure", "asObject"):
            if not re.search(rf"executed method AllocationProbe\.{name}\(.* exit=return", alloc.stderr):
                raise SystemExit(f"Expected compiled return for AllocationProbe.{name}")
        for op, name in [("invokeinterface", "dispatch"), ("invokevirtual", "virtual"), ("aastore", "store")]:
            if f"fallback count=1 guard {op} AllocationProbe.{name}(" not in alloc.stderr:
                raise SystemExit(f"Expected a single fallback in AllocationProbe.{name}")
        if not re.search(r"fallback count=(?:[2-9]|[1-9]\d+) guard newarray AllocationProbe\.pressure", alloc.stderr):
            raise SystemExit("Expected allocation pressure to return to the interpreter before GC")
        print("AllocationProbe passed, class identity, two receiver types, array stores and GC verified")

        subprocess.run(["jar", "cfe", jar, "LargeMethodProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        for options in (["-Xjit"], ["-Xjit-tiered", "-Xjit-sync"]):
            result = run(vm, *options, "-Xjit-threshold=3", "-verbose:jit", "-Xjit-stats")
            if result.stdout != expected:
                raise SystemExit(f"LargeMethodProbe mismatch {options}: {result.stdout!r}")
            compiled = "executed method LargeMethodProbe.large(" in result.stderr
            if compiled != ("-Xjit-tiered" in options) or "executed method LargeMethodProbe.oversized(" in result.stderr:
                raise SystemExit(f"Unexpected large-method compilation {options}")
            if "-Xjit-tiered" in options and "executed method LargeMethodProbe.caller(" not in result.stderr:
                raise SystemExit("Expected a separate compiled caller for the large method")
        print("LargeMethodProbe passed, tiered method size limits verified")

        subprocess.run(["jar", "cfe", jar, "ArrayTypeProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        for options in (["-Xint"], ["-Xjit"], ["-Xjit-tiered", "-Xjit-sync"], ["-Xjit-tiered"]):
            result = run(vm, *options, "-Xjit-threshold=3", "-Xmx2m", "-verbose:jit", "-Xjit-stats")
            if result.stdout != expected:
                raise SystemExit(f"ArrayTypeProbe mismatch {options}: {result.stdout!r}")
            if "-Xjit" in options or "-Xjit-sync" in options:
                for method in ("cast", "replace", "putInts", "putParents", "putRows", "component", "allocate"):
                    if not re.search(rf"executed method ArrayTypeProbe\.{method}\(.* exit=return", result.stderr):
                        raise SystemExit(f"Missing compiled ArrayTypeProbe.{method} {options}")
        print("ArrayTypeProbe passed, covariant arrays, stores, casts, clone and partial copies verified")

        subprocess.run(["jar", "cfe", jar, "OpcodeProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        for options in (["-Xint"], ["-Xjit"], ["-Xjit-tiered", "-Xjit-sync"]):
            result = run(vm, *options, "-Xjit-threshold=3", "-Xmx8m", "-verbose:jit")
            if result.stdout != expected:
                raise SystemExit(f"OpcodeProbe mismatch {options}: {result.stdout!r}")
            if "-Xint" not in options:
                for name in ("increment", "divide", "dense", "sparse", "single", "twice", "matrix", "partial"):
                    if not re.search(rf"executed method OpcodeProbe\.{name}\(.* exit=return", result.stderr):
                        raise SystemExit(f"Missing compiled OpcodeProbe.{name} {options}")
        print("OpcodeProbe passed, stack shuffles, division, switches, remainders and arrays verified")

        subprocess.run(["jar", "cfe", jar, "BranchProbe", *classes], cwd=temp, check=True)
        for args in [(), ("primed",)]:
            expected = run("java", "-Xint", program_args=args)
            branch = run(vm, "-Xjit", "-Xjit-stats", "-verbose:jit", "-Xmx64m", program_args=args)
            if branch.stdout != expected.stdout:
                raise SystemExit(f"BranchProbe {args} output mismatch: {branch.stdout!r}")
            log = branch.stderr
            if check_stats(log)["skipped"]:
                raise SystemExit("Dead loop temporaries should not prevent OSR re-entry")
            for method in ("BranchProbe.merge", "BranchProbe.read", "BranchProbe.call",
                           "BranchProbe.arrayLength", "java/util/HashMap.put"):
                if not re.search(rf"executed method {re.escape(method)}\(.* exit=return", log):
                    raise SystemExit(f"Expected compiled return for {method} {args}")
            if len(set(re.findall(r"executed loop BranchProbe\.earlyExit\(.* pc=(\d+\.\.\d+).* exit=loop-end", log))) < 2:
                raise SystemExit("OSR must accept branches beyond the sampled backedge")
            if "executed loop BranchProbe.loop(" not in log:
                raise SystemExit("Expected OSR with mixed temporary types and a long live after the loop")
            if not re.search(r"executed loop BranchProbe\.replace\(.* exit=loop-end", log):
                raise SystemExit(f"HashMap replacement loop did not finish in compiled code {args}")
            if "fallback count=1 guard invokevirtual BranchProbe.call(" not in log:
                raise SystemExit("Only the overriding child should require virtual dispatch")
            if re.search(r"fallback .* (?:getfield|putfield) (?:BranchProbe\.read|java/util/HashMap\.putVal)\(", log):
                raise SystemExit(f"Unexpected field fallback {args}")
        print("BranchProbe passed, mixed locals, cold branches, override and HashMap writes verified")

        subprocess.run(["jar", "cfe", jar, "RecursionProbe", *classes], cwd=temp, check=True)
        flags = (vm, "-Xjit", "-Xjit-threshold=1", "-Xjit-stats", "-verbose:jit")
        direct = run(*flags)
        if direct.stdout != run("java", "-Xint").stdout:
            raise SystemExit(f"Direct recursion output mismatch: {direct.stdout!r}")
        check_stats(direct.stderr)
        for name in ("fib", "product", "sum", "halve", "even", "stride", "choose", "tree", "rotate"):
            if not re.search(rf"executed method RecursionProbe\.{name}\(.* exit=return", direct.stderr):
                raise SystemExit(f"Missing compiled return for RecursionProbe.{name}")
        if ("hot count=2 RecursionProbe.fib(I)I" not in direct.stderr
                or re.search(r"fallback .* RecursionProbe\.", direct.stderr)):
            raise SystemExit("Expected a single JIT entry per fib(20), with no interpreter fallback")
        guarded = run(*flags, program_args=("guards",))
        if guarded.stdout != run("java", "-Xint", program_args=("guards",)).stdout:
            raise SystemExit(f"Recursion fallback output mismatch: {guarded.stdout!r}")
        if not re.search(r"calls refills=[1-9]", guarded.stderr) or "guard invokestatic RecursionProbe.tree(" in guarded.stderr:
            raise SystemExit("Expected the long recursive tree to renew its budget in compiled code")
        for detail in ("guard invokestatic RecursionProbe.depth(", "guard idiv RecursionProbe.divide("):
            if detail not in guarded.stderr:
                raise SystemExit(f"Missing recursion guard: {detail}")
        tiered = (vm, "-Xjit-tiered", "-Xjit-sync", "-Xjit-threshold=1")
        if run(*tiered, program_args=("guards",)).stdout != guarded.stdout:
            raise SystemExit("Tiered recursive calls changed the results of the guard tests")
        boundary = ("stack", "limit")
        expected = run(vm, "-Xint", program_args=boundary).stdout
        if "overflow at" not in expected or any(
                run(*mode, program_args=boundary).stdout != expected for mode in (flags, tiered)):
            raise SystemExit("Direct recursion changed the Java stack overflow boundary")
        for method in ("RecursionProbe.walk(", "RecursionProbe$Node.total(", "RecursionProbe.find("):
            if "executed method " + method not in guarded.stderr:
                raise SystemExit(f"Object recursion did not compile: {method}")
        print("RecursionProbe passed, object and primitive calls, depth, budget, exceptions and side effects verified")

        subprocess.run(["jar", "cfe", jar, "CallProbe", *classes], cwd=temp, check=True)
        flags = (vm, "-Xjit", "-Xjit-threshold=3", "-Xjit-stats", "-verbose:jit", "-Xmx2m")
        expected = run("java", "-Xint").stdout
        calls = run(*flags)
        if calls.stdout != expected or re.search(r"fallback .* CallProbe", calls.stderr):
            raise SystemExit("Unexpected fallback between compiled methods")
        for method in ("CallProbe$Input.read", "CallProbe.parse", "CallProbe.outer"):
            if not re.search(rf"executed method {re.escape(method)}\(.* exit=return", calls.stderr):
                raise SystemExit(f"Expected compiled return for {method}")
        pressure = run(*flags, "-verbose:gc", program_args=("pressure",))
        if pressure.stdout != run("java", "-Xint", program_args=("pressure",)).stdout:
            raise SystemExit("Nested fallback lost a result or repeated a write")
        for detail in (gc_label, "guard newarray CallProbe$Input.read", "guard ldiv CallProbe$Input.read"):
            if detail not in pressure.stderr:
                raise SystemExit(f"Missing nested fallback: {detail}")
        evicted = run(*flags, "-Xjit-cache-entries=1")
        if evicted.stdout != expected or "guard invokeinterface CallProbe.parse" not in evicted.stderr:
            raise SystemExit("Expected interpreter dispatch after target eviction")
        print("CallProbe passed, nested calls, side effects, exception, GC and eviction verified")

        subprocess.run(["jar", "cfe", jar, "ObjectFillProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        filled = run(vm, "-Xjit-tiered", "-Xjit-sync", "-Xjit-threshold=3", "-Xmx2m", "-verbose:gc")
        if filled.stdout != expected or gc_label not in filled.stderr:
            raise SystemExit(f"ObjectFillProbe mismatch: {filled.stdout!r}")
        print("ObjectFillProbe passed, publication, GC, array types and constructor effects verified")

        subprocess.run(["jar", "cfe", jar, "OptimizationProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        optimized = run(*flags)
        if run(vm, "-Xint").stdout != expected or optimized.stdout != expected:
            raise SystemExit("OptimizationProbe output mismatch")
        for method in ("accumulate", "update", "twice", "move", "cast", "type"):
            if not re.search(rf"executed method OptimizationProbe\.{method}\(.* exit=return", optimized.stderr):
                raise SystemExit(f"Expected compiled return for OptimizationProbe.{method}")
        print("OptimizationProbe passed, inheritance, mutable statics, bounds and array copies verified")

        subprocess.run(["jar", "cfe", jar, "DirectCallProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        direct = run(*flags)
        startup = run(vm, "-Xjit-startup", *flags[2:])
        if any(r.stdout != expected for r in (run(vm, "-Xint"), direct, startup)):
            raise SystemExit("DirectCallProbe output mismatch")
        for method in ("DirectCallProbe.read", "DirectCallProbe.element", "DirectCallProbe.lookup",
                       "DirectCallProbe.update", "DirectCallProbe.narrow",
                       "DirectCallProbe.identity", "DirectCallProbe.hash",
                       "DirectCallProbe.accepts", "DirectCallProbe.assignable",
                       "java/util/concurrent/ConcurrentHashMap.tabAt"):
            for result in (direct, startup):
                if not re.search(rf"executed method {re.escape(method)}\(.* exit=return", result.stderr):
                    raise SystemExit(f"Expected compiled return for {method} in {result.args[1]}")
        # The first call can come from locale initialization with an unrelated key type.
        for result in (direct, startup):
            completed = re.search(r"returned count=(\d+) java/util/concurrent/ConcurrentHashMap\.get\(", result.stderr)
            if not completed or int(completed.group(1)) < 128:
                raise SystemExit(f"Expected 128 compiled map reads in {result.args[1]}")
        if "fallback count=1 guard aastore DirectCallProbe.update(" not in direct.stderr:
            raise SystemExit("Expected one fallback on the out-of-bounds write")
        print("DirectCallProbe passed, volatile reads, wide arguments, narrow result and fallback verified")

        subprocess.run(["jar", "cfe", jar, "ExceptionProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        if run(vm, "-Xint").stdout != expected:
            raise SystemExit("ExceptionProbe interpreter output mismatch")
        for mode in ("-Xjit", "-Xjit-startup"):
            probe = run(vm, mode, *flags[2:])
            if probe.stdout != expected:
                raise SystemExit(f"ExceptionProbe {mode} lost a local or repeated a write")
            check_stats(probe.stderr)
            check_deep_calls(probe.stderr)
            for name in ("caught", "outer", "rethrow", "read", "byClass", "byInterface"):
                if not re.search(rf"executed method ExceptionProbe\.{name}\(.* exit=return", probe.stderr):
                    raise SystemExit(f"Missing compiled return for ExceptionProbe.{name}")
            for detail in ("count=1 guard ldiv ExceptionProbe$Changed.get(",
                           "count=2 guard iaload ExceptionProbe.inner(",
                           "count=1 guard idiv ExceptionProbe.caught(",
                           "count=1 guard idiv ExceptionProbe.rethrow("):
                if detail not in probe.stderr:
                    raise SystemExit(f"Missing exception fallback: {detail}")
            for method in ("byClass", "byInterface", "read"):
                misses = re.findall(rf"fallback count=(\d+) guard invoke\w+ ExceptionProbe\.{method}\(", probe.stderr)
                if not misses or sum(map(int, misses)) > 4:
                    raise SystemExit(f"Failed to adapt to the new receiver in {method}")
        print("ExceptionProbe passed, handler locals, nested calls, finally, rethrow and receiver changes verified")

        subprocess.run(["jar", "cfe", jar, "InitProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        init = run(vm, "-Xjit", "-Xjit-stats", "-verbose:jit")
        if run(vm, "-Xint").stdout != expected or init.stdout != expected:
            raise SystemExit(f"InitProbe output mismatch: {init.stdout!r}")
        for name in ("InitProbe$Table.<clinit>", "InitProbe$Table.mix", "InitProbe$Broken.<clinit>",
                     "InitProbe.caught", "java/io/BufferedReader.readLine",
                     "sun/nio/cs/UTF_8$Decoder.decodeArrayLoop"):
            if f"executed loop {name}(" not in init.stderr:
                raise SystemExit(f"Missing compiled loop in {name}")
        for name in ("InitProbe.caught", "InitProbe$Broken.<clinit>"):
            if f"fallback count=1 guard idiv {name}(" not in init.stderr:
                raise SystemExit(f"Missing division fallback in {name}")
        print("InitProbe passed, static initialization, failed initialization, catch and finally verified")

        subprocess.run(["jar", "cfe", jar, "RetryProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        for options in (("-Xjit",), ("-Xjit-tiered", "-Xjit-sync"), ("-Xjit-tiered",)):
            retry = run(vm, *options, "-Xjit-threshold=16", "-verbose:jit", "-Xjit-stats")
            if retry.stdout != expected:
                raise SystemExit(f"RetryProbe {options} output mismatch: {retry.stdout!r}")
            for kind, name in (("method", "read"), ("loop", "sum")):
                site = "RetryProbe$Helper." + name + "("
                if (retry.stderr.count("rejected class-not-ready " + site) != 1
                        or f"executed {kind} {site}" not in retry.stderr):
                    raise SystemExit(f"RetryProbe {options}: expected a single wait then compiled {site}")
            if retry.stderr.count("rejected synchronized RetryProbe$Helper.locked(") != 1:
                raise SystemExit(f"RetryProbe {options}: permanent rejection should not be retried")
        for mode in ("-Xjit", "-Xjit-tiered"):
            cold = run(vm, mode, "-Xjit-sync", "-Xjit-threshold=1", "-verbose:jit", "-Xjit-stats")
            if cold.stdout != expected:
                raise SystemExit(f"RetryProbe {mode} output mismatch: {cold.stdout!r}")
            for name in ("choose", "text", "array", "type", "create", "inherited"):
                site = "RetryProbe." + name + "("
                if (cold.stderr.count("rejected unresolved " + site) != 1
                        or "executed method " + site not in cold.stderr):
                    raise SystemExit(f"RetryProbe {mode}: expected compilation after resolving {site}")
        print("RetryProbe passed, class initialization retry, OSR and permanent rejection verified")

        subprocess.run(["jar", "cfe", jar, "CacheProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint")
        # Compilation counts include daemon threads such as Finalizer. Each thread
        # has its own CLOCK cache, so inspect the entries executed by CacheProbe.
        for slots in (1, 2):
            small = run(vm, "-Xjit", "-Xjit-threshold=2", f"-Xjit-cache-entries={slots}",
                        "-verbose:jit", "-Xjit-stats")
            counts = check_stats(small.stderr)
            if not counts["evicted"] or "[jit-stats] snapshot" in small.stderr:
                raise SystemExit(f"Unexpected cache statistics: {counts}")
            if small.stdout != expected.stdout:
                raise SystemExit(f"CacheProbe output mismatch: {small.stdout!r}")
            hits = re.findall(r"\[jit\] executed (method|loop) CacheProbe\.(\w+)\(", small.stderr)
            methods = [name for kind, name in hits if kind == "method"]
            prefix = ["prime", "hot", "cold", "late"]
            if slots == 1:
                prefix.append("hot")
            prefix.append("cold")
            if methods[:len(prefix)] != prefix or hits.count(("loop", "loop")) != 2:
                raise SystemExit(f"Unexpected cache replacements with {slots} slots: {hits}")
        print("CacheProbe passed, hot method kept, evicted method and loop recompiled")

        # Reuse the existing probes with both tiers enabled and compare every line.
        for name in ("JitProbe", "AllocationProbe", "BranchProbe", "RecursionProbe", "CallProbe",
                     "OptimizationProbe", "DirectCallProbe", "ExceptionProbe", "InitProbe", "CacheProbe"):
            subprocess.run(["jar", "cfe", jar, name, *classes], cwd=temp, check=True)
            expected = run("java", "-Xint").stdout
            extra = ("-Xjit-stats", "-verbose:jit") if name == "ExceptionProbe" else ()
            candidate = run(vm, "-Xjit-tiered", "-Xjit-sync", "-Xjit-threshold=3", "-Xmx64m", *extra)
            if candidate.stdout != expected:
                raise SystemExit(f"Tiered JIT mismatch in {name}")
            if name == "ExceptionProbe":
                check_deep_calls(candidate.stderr)
                if "promoted ExceptionProbe.construct(" not in candidate.stderr:
                    raise SystemExit("Missing optimized constructor calls")
                misses = re.findall(r"fallback count=(\d+) \w+ invokespecial ExceptionProbe\$(?:Base|Parent)\.<init>", candidate.stderr)
                if sum(map(int, misses)) > 2:
                    raise SystemExit("Repeated fallback on super() with a known receiver")
        print("Tiered JIT passed all 10 existing Java entry points")

        subprocess.run(["jar", "cfe", jar, "ConcatProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        for options in (["-Xjit-tiered", "-Xjit-sync"], ["-Xjit-tiered"]):
            result = run(vm, *options, "-Xjit-threshold=3", "-Xmx2m", "-verbose:jit", "-verbose:gc")
            if result.stdout != expected or gc_label not in result.stderr:
                raise SystemExit(f"ConcatProbe output or GC mismatch {options}: {result.stdout!r}")
            if "-Xjit-sync" in options:
                joined = re.search(r"promoted ConcatProbe\.\w+\(.*string_join=[1-9]", result.stderr)
                if not joined:
                    raise SystemExit("Unexpected String.concat fast path")
                for method, count in (("path", 1), ("fields", 1), ("interrupted", 1),
                                      ("sized", 1), ("sizedPartial", 1), ("indexed", 1),
                                      ("appendPart", 1),
                                      ("existing", 0), ("branch", 0)):
                    if not re.search(rf"promoted ConcatProbe\.{method}\(.*concat={count}\b", result.stderr):
                        raise SystemExit(f"Unexpected StringBuilder fusion in ConcatProbe.{method}")
        print("ConcatProbe passed, UTF-16, capacity, exceptions, guards and GC verified")

        subprocess.run(["jar", "cfe", jar, "DirectConcatProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        for options in (["-Xjit-tiered", "-Xjit-sync"], ["-Xjit-tiered"]):
            result = run(vm, *options, "-Xjit-threshold=3", "-Xmx2m", "-verbose:jit", "-verbose:gc")
            if result.stdout != expected or gc_label not in result.stderr:
                raise SystemExit(f"DirectConcatProbe output or GC mismatch {options}")
            if "-Xjit-sync" in options:
                for method, counter in (("store", "concat"), ("three", "concat"),
                                        ("other", "builder_reuse"), ("reuseStore", "builder_reuse"),
                                        ("join", "string_join")):
                    found = re.search(rf"promoted DirectConcatProbe\.{method}\(.*{counter}=[1-9]", result.stderr)
                    if not found:
                        raise SystemExit(f"Unexpected {counter} in DirectConcatProbe.{method}")
        print("DirectConcatProbe passed, alignment, array stores, builder reuse and identity verified")

        subprocess.run(["jar", "cfe", jar, "GuardProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        for options in (["-Xjit"], ["-Xjit-tiered", "-Xjit-sync"], ["-Xjit-tiered"]):
            result = run(vm, *options, "-Xjit-threshold=3", "-Xmx2m", "-verbose:jit", "-verbose:gc", "-Xjit-stats")
            if re.search(r"fallback .* loop-array .* GuardProbe\.optional\(", result.stderr):
                raise SystemExit("A conditional array access caused a loop entry fallback")
            if result.stdout != expected or gc_label not in result.stderr:
                raise SystemExit(f"GuardProbe output or GC mismatch {options}: {result.stdout!r}")
            if "-Xjit-sync" in options:
                if not re.search(r"promoted GuardProbe\.independent\(.*fast_loops=2 kernels=2", result.stderr):
                    raise SystemExit("Expected both independent loops to get a compiled kernel")
                for name in ("repeat", "indexed", "nested", "resume", "walk", "traverse", "scan", "readList", "locate",
                             "transfer", "afterWrite", "itemSum", "extremes", "fold", "selected",
                             "rangeSum", "wideSum", "optional", "independent"):
                    if f"promoted GuardProbe.{name}(" not in result.stderr:
                        raise SystemExit(f"Missing optimized loop in GuardProbe.{name}")
                if "continued GuardProbe.resume(" not in result.stderr:
                    raise SystemExit("Expected loop re-entry after the interpreted call")
        print("GuardProbe passed, iterators, cursor recovery, dispatch, bounds and GC re-entry verified")

        subprocess.run(["jar", "cfe", jar, "CollectionProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint", "-Xmx16m").stdout
        for options in (["-Xjit"], ["-Xjit-tiered", "-Xjit-sync"], ["-Xjit-tiered"]):
            result = run(vm, *options, "-Xjit-threshold=3", "-Xmx8m", "-verbose:jit", "-Xjit-stats")
            if result.stdout != expected or "Exception in thread" in result.stderr:
                raise SystemExit(f"CollectionProbe mismatch {options}: {result.stdout!r}")
            check_stats(result.stderr)
            if "-Xjit-sync" in options:
                for entry in ("method CollectionProbe$Counter.add(", "method CollectionProbe$Counter.nested(",
                              "loop CollectionProbe.loop(", "method CollectionProbe$Parent.apply("):
                    if "executed " + entry not in result.stderr:
                        raise SystemExit(f"CollectionProbe missing compiled {entry}")
                misses = re.findall(r"fallback count=(\d+) \w+ invokevirtual CollectionProbe\$Parent.apply\(", result.stderr)
                if sum(map(int, misses)) > 8:
                    raise SystemExit("Cold virtual target repeatedly fell back after resolution")
        print("CollectionProbe passed, virtual dispatch, synchronized calls, CAS, resize and OSR verified")

        subprocess.run(["jar", "cfe", jar, "VirtualProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        result = run(vm, "-Xjit-tiered", "-Xjit-sync", "-Xjit-threshold=3", "-Xjit-stats",
                     "-verbose:jit", "-Xmx16m")
        check_stats(result.stderr)
        if result.stdout != expected:
            raise SystemExit(f"VirtualProbe mismatch: {result.stdout!r}")
        for method in ("local", "escape", "recover", "overwritten", "ordered", "narrow"):
            eliminated = int(method == "local")
            if not re.search(rf"promoted VirtualProbe\.{method}\(.*eliminated={eliminated}\b", result.stderr):
                raise SystemExit(f"Unexpected scalar replacement in VirtualProbe.{method}")
        refreshed = re.search(r"tier .*refreshed=(\d+)", result.stderr)
        if (result.stderr.count("promoted VirtualProbe.choose(") != 3 or
                not refreshed or int(refreshed[1]) < 2):
            raise SystemExit("Expected one refresh for each late branch of VirtualProbe.choose")
        print("VirtualProbe passed, scalar replacement, escape, recovery and late resolution verified")

        # Use deterministic thresholds for coverage. Also run the real worker.
        subprocess.run(["jar", "cfe", jar, "TieredProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        tiered = [vm, "-Xjit-tiered", "-Xjit-threshold=3", "-Xmx2m",
                  "-Xjit-stats", "-verbose:jit", "-verbose:gc"]
        for extra in (["-Xjit-sync"], [], ["-Xjit-sync", "-Xjit-cache-entries=1"]):
            result = run(*tiered, *extra)
            if result.stdout != expected:
                raise SystemExit(f"Tiered result mismatch {extra}: {result.stdout!r}")
            check_stats(result.stderr)
            if gc_label not in result.stderr:
                raise SystemExit("Expected GC while a compiled caller is suspended")
            if extra == ["-Xjit-sync"]:
                for detail in ("continued TieredProbe.outer(", "executed method TieredProbe.leaf(",
                               "promoted TieredProbe.aggregate(", "guard ldiv TieredProbe.transform(",
                               "promoted TieredProbe.sum(",
                               "count=1 guard monitorenter TieredProbe.lockedDivide(",
                               "count=1 guard idiv TieredProbe.lockedDivide(",
                               "continued TieredProbe.descend(", "link-miss depth count=",
                               "rejected synchronized TieredProbe.middle("):
                    if detail not in result.stderr:
                        raise SystemExit(f"Missing tiered path: {detail}")
                if not re.search(r"executed method TieredProbe\.capture\(.* exit=return", result.stderr):
                    raise SystemExit("Expected compiled lambda capture")
                if not re.search(r"tier .*shared=[1-9]", result.stderr):
                    raise SystemExit("No compiled entry shared across threads")
                if not re.search(r"bridge continued=[1-9]\d* typed=[1-9]\d*", result.stderr):
                    raise SystemExit("Expected typed compiled calls and resumed machine code")
            elif not extra and "promoted " not in result.stderr:
                raise SystemExit("Background compilation did not publish an optimized method")
        print("TieredProbe passed, Java calls, typed ABI, GC, exceptions and eviction verified")

        subprocess.run(["jar", "cfe", jar, "IntrinsicProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        result = run(vm, "-Xjit-tiered", "-Xjit-sync", "-Xjit-threshold=2", "-Xmx8m",
                     "-Xintrinsics-stats")
        if result.stdout != expected:
            raise SystemExit(f"IntrinsicProbe mismatch with statistics: {result.stdout!r}")
        hits = re.findall(r"^\[intrinsic\] hits=[1-9]\d* fallback=\d+ (\S+)", result.stderr, re.M)
        for sig in ("java/util/HashMap.getNode(", "java/util/HashMap.putVal(", "java/util/HashMap.resize(",
                    "Object.clone(", "Object.equals(", "System.nanoTime(",
                    "Arrays.equals([D", "Arrays.fill([B", "Long.bitCount(", "Integer.reverse(", "Math.sqrt(",
                    "String.charAt(", "String.compareTo(", "StringBuilder.append(I"):
            if not any(sig in name for name in hits):
                raise SystemExit(f"Unexercised intrinsic {sig}")
        for options in (["-Xint"], ["-Xjit", "-Xjit-threshold=2"], ["-Xjit-tiered", "-Xjit-threshold=2"]):
            result = run(vm, *options, "-Xmx8m")
            if result.stdout != expected or "[intrinsic]" in result.stderr:
                raise SystemExit(f"IntrinsicProbe output or diagnostics mismatch {options}")
        print("IntrinsicProbe passed, Java 8 results, intrinsic hits and fallback verified")

        subprocess.run(["jar", "cfe", jar, "RelocationProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        for mode in ("-Xint", "-Xjit", "-Xjit-tiered"):
            result = run(vm, mode, "-Xjit-threshold=8", "-Xmx2m", "-verbose:gc")
            if result.stdout != expected or gc_label not in result.stderr:
                raise SystemExit(f"RelocationProbe mismatch in {mode} {result.stderr[-800:]}")
            if large_heap:
                result = run(vm, mode, "-Xjit-threshold=8", "-Xmx32g", program_args=("large",))
                if result.stdout != expected:
                    raise SystemExit(f"Large heap mismatch in {mode}")
        print("RelocationProbe passed in all 3 modes" + (", including large heap" if large_heap else ""))


if __name__ == "__main__":
    main()
