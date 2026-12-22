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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=ROOT / "bin/tomato")
    vm = parser.parse_args().tomato.resolve()
    with tempfile.TemporaryDirectory() as temp:
        jar = Path(temp) / "probe.jar"
        subprocess.run(["javac", "--release", "8", "-encoding", "UTF-8", "-d", temp, SOURCE,
                        SOURCE.with_name("LibraryProbe.java"), SOURCE.with_name("GenericProbe.java"),
                        SOURCE.with_name("CacheProbe.java"), SOURCE.with_name("HeapProbe.java"),
                        SOURCE.with_name("AllocationProbe.java"), SOURCE.with_name("BranchProbe.java"),
                        SOURCE.with_name("RecursionProbe.java"), SOURCE.with_name("CallProbe.java"),
                        SOURCE.with_name("OptimizationProbe.java"), SOURCE.with_name("InitProbe.java")], check=True)
        classes = sorted(p.name for p in Path(temp).glob("*.class"))
        subprocess.run(["jar", "cfe", jar, "JitProbe", *classes], cwd=temp, check=True)

        def run(*args, program_args=()):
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
        if not counts["budget"] or not counts["loop_ends"]:
            raise SystemExit("Expected both budget exits and completed loops")
        for detail in ("rejected synchronized JitProbe.locked", "rejected exception-table JitProbe.caught",
                       "guard idiv GenericProbe$Scale.divide(II)I pc=", "guard iastore HeapProbe.nested",
                       "unsupported invokevirtual", "JitProbe.once(I)V loop="):
            if detail not in stats.stderr:
                raise SystemExit(f"Missing JIT stats: {detail}")
        final = stats.stderr.split("[jit-stats] final ")[-1]
        for label, key in [("hot", "executions"), ("opcode", "fallbacks"), ("fallback", "fallbacks")]:
            values = re.findall(rf"\[jit-stats\] {label} count=(\d+)", final)
            if sum(map(int, values)) != counts[key]:
                raise SystemExit(f"Incorrect JIT totals for {label}")
        print("JIT stats passed, snapshots, inline fallback locations and exit counts verified")
        if "[Full GC #" not in jit.stderr:
            raise SystemExit("Expected a Full GC with the small test heap")
        hits = re.findall(r"\[jit\] executed (method|loop) JitProbe\.(\w+)\(", jit.stderr)
        for name in ("step fold nested dense sparse shifts wide divide copy bytes arrays "
                     "floating casts choose").split():
            if hits.count(("method", name)) != 1:
                raise SystemExit(f"Expected a single compiled entry for {name}, saw {hits}")
        if ("loop", "once") not in hits or any(
                ("method", m) in hits for m in ("once", "locked", "caught", "main")):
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

        subprocess.run(["jar", "cfe", jar, "AllocationProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint")
        alloc = run(vm, "-Xjit", "-Xjit-threshold=3", "-Xmx2m", "-verbose:gc", "-verbose:jit", "-Xjit-stats")
        if run(vm, "-Xint", "-Xmx2m").stdout != expected.stdout:
            raise SystemExit("AllocationProbe interpreter output mismatch")
        if alloc.stdout != expected.stdout or "[Full GC #" not in alloc.stderr:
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
        for name in ("fib", "product", "sum", "halve", "even"):
            if not re.search(rf"executed method RecursionProbe\.{name}\(.* exit=return", direct.stderr):
                raise SystemExit(f"Missing compiled return for RecursionProbe.{name}")
        if ("hot count=2 RecursionProbe.fib(I)I" not in direct.stderr
                or re.search(r"fallback .* RecursionProbe\.", direct.stderr)):
            raise SystemExit("Expected a single JIT entry per fib(20), with no interpreter fallback")
        guarded = run(*flags, program_args=("guards",))
        if guarded.stdout != run("java", "-Xint", program_args=("guards",)).stdout:
            raise SystemExit(f"Recursion fallback output mismatch: {guarded.stdout!r}")
        for detail in ("guard invokestatic RecursionProbe.fib(", "guard invokestatic RecursionProbe.depth(",
                       "guard idiv RecursionProbe.divide("):
            if detail not in guarded.stderr:
                raise SystemExit(f"Missing recursion guard: {detail}")
        boundary = ("stack", "limit")
        expected = run(vm, "-Xint", program_args=boundary).stdout
        if "overflow at" not in expected or run(*flags, program_args=boundary).stdout != expected:
            raise SystemExit("Direct recursion changed the Java stack overflow boundary")
        print("RecursionProbe passed, primitive calls, depth, budget, exceptions and side effects verified")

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
        for detail in ("[Full GC #", "guard newarray CallProbe$Input.read", "guard ldiv CallProbe$Input.read"):
            if detail not in pressure.stderr:
                raise SystemExit(f"Missing nested fallback: {detail}")
        evicted = run(*flags, "-Xjit-cache-entries=1")
        if evicted.stdout != expected or "guard invokeinterface CallProbe.parse" not in evicted.stderr:
            raise SystemExit("Expected interpreter dispatch after target eviction")
        print("CallProbe passed, nested calls, side effects, exception, GC and eviction verified")

        subprocess.run(["jar", "cfe", jar, "OptimizationProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint").stdout
        optimized = run(*flags)
        if run(vm, "-Xint").stdout != expected or optimized.stdout != expected:
            raise SystemExit("OptimizationProbe output mismatch")
        for method in ("accumulate", "update", "twice", "move"):
            if not re.search(rf"executed method OptimizationProbe\.{method}\(.* exit=return", optimized.stderr):
                raise SystemExit(f"Expected compiled return for OptimizationProbe.{method}")
        print("OptimizationProbe passed, inheritance, mutable statics, bounds and array copies verified")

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

        subprocess.run(["jar", "cfe", jar, "CacheProbe", *classes], cwd=temp, check=True)
        expected = run("java", "-Xint")
        small = run(vm, "-Xjit", "-Xjit-threshold=2", "-Xjit-cache-entries=2", "-verbose:jit", "-Xjit-stats")
        counts = check_stats(small.stderr)
        if counts["evicted"] != counts["compiled"] - 2 or "[jit-stats] snapshot" in small.stderr:
            raise SystemExit(f"Unexpected cache statistics: {counts}")
        if small.stdout != expected.stdout:
            raise SystemExit(f"CacheProbe output mismatch: {small.stdout!r}")
        hits = re.findall(r"\[jit\] executed (method|loop) CacheProbe\.(\w+)\(", small.stderr)
        methods = [name for kind, name in hits if kind == "method"]
        if methods[:5] != ["prime", "hot", "cold", "late", "cold"] or hits.count(("loop", "loop")) != 2:
            raise SystemExit(f"Unexpected cache replacements: {hits}")
        single = run(vm, "-Xjit", "-Xjit-threshold=2", "-Xjit-cache-entries=1", "-Xjit-stats")
        counts = check_stats(single.stderr)
        if single.stdout != expected.stdout or counts["evicted"] != counts["compiled"] - 1:
            raise SystemExit("CLOCK failed with a single cache slot")
        print("CacheProbe passed, hot method kept, evicted method and loop recompiled")


if __name__ == "__main__":
    main()
