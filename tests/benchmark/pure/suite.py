"""Compile the work once. The generated driver calls each concrete method directly."""
import re
import subprocess
from pathlib import Path
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent

# One row per group. Method names are also the stable sample IDs.
GROUPS = [
    ("整数", "Compute", "mixed gcd sieve bits"),
    ("浮点", "Compute", "dot matrix polynomial mandelbrot"),
    ("分支", "Compute", "predictable unpredictable nestedBranch dispatch"),
    ("循环", "Compute", "single nestedLoop accumulators stride"),
    ("数组", "Memory", "sequential randomAccess twoDimensional copy"),
    ("对象", "Memory", "fields writeFields chain nestedObject"),
    ("调用", "Memory", "staticCall virtualCall interfaceCall polymorphic"),
    ("递归", "Algorithms", "fibonacci hanoi binarySearch traversal"),
    ("排序", "Algorithms", "quickSort mergeSort heapSort insertionSort"),
    ("数据结构", "Structures", "vector linkedList searchTree priorityQueue"),
    ("哈希表", "Structures", "lookup insert collisions resize"),
    ("文本", "Text", "textHash textCompare joinText formatInt"),
    ("综合", "Applications", "settlement database evaluate parseJson graph"),
]
CASES = {name: (group, cls) for group, cls, methods in GROUPS for name in methods.split()}
PREPARE = {"settlement": "prepareOrders", "evaluate": "prepareExpression",
           "parseJson": "prepareJson", "graph": "prepareGraph"}
# Allocation in the operation itself, excluding fixture construction and logging.
ALLOCATING = set("vector linkedList searchTree priorityQueue insert resize joinText formatInt "
                 "database evaluate parseJson".split())
EQUIVALENT = [
    "single nestedLoop accumulators stride twoDimensional traversal",
    "predictable unpredictable", "staticCall virtualCall interfaceCall",
    "quickSort mergeSort heapSort insertionSort searchTree priorityQueue",
    "lookup collisions", "insert resize", "copy vector linkedList",
]


def driver(names):
    template = (HERE / "measure.java.in").read_text(encoding="utf-8")
    methods = []
    for name in names:
        prepare = f"input.{PREPARE[name]}();" if name in PREPARE else ""
        methods.append(template.replace("@CLASS@", CASES[name][1])
                       .replace("@METHOD@", name).replace("@PREPARE@", prepare))
    calls = "\n".join(f"        measure_{name}();" for name in names)
    return """public final class Driver {
    private static volatile long sink;
    private static int seed, samples;
    private static long warmup, duration;

    public static void main(String[] args) {
        seed = Integer.parseInt(args[0]);
        warmup = Integer.parseInt(args[1]) * 1000000L;
        duration = Integer.parseInt(args[2]) * 1000000L;
        samples = Integer.parseInt(args[3]);
""" + calls + "\n    }\n" + "\n".join(methods) + "}\n"


def build(folder, jdk, names):
    classes = folder / "classes"
    classes.mkdir()
    source = folder / "Driver.java"
    source.write_text(driver(names), encoding="utf-8")
    subprocess.run([jdk / "bin/javac", "-source", "1.6", "-target", "1.6", "-Xlint:-options",
                    "-encoding", "UTF-8", "-g:none", "-d", classes,
                    *sorted(HERE.glob("*.java")), source], check=True)
    files = sorted(classes.glob("*.class"))
    # Check actual constant pools, including library calls inserted by javac.
    dump = subprocess.check_output([jdk / "bin/javap", "-verbose", "-classpath", classes,
                                    *(f.stem for f in files if f.stem != "Driver")], text=True)
    (folder / "bytecode.txt").write_text(dump, encoding="utf-8")
    forbidden = set(re.findall(r"(?:java|javax|sun)/[\w/$]+", dump)) - {"java/lang/Object"}
    if forbidden:
        raise RuntimeError(f"测试逻辑包含标准库依赖 {sorted(forbidden)}")
    jar = folder / "pure.jar"
    with ZipFile(jar, "w") as out:
        out.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\nMain-Class: Driver\r\n\r\n")
        for f in files:
            code = f.read_bytes()
            if int.from_bytes(code[6:8], "big") != 50:
                raise RuntimeError(f"{f.name} 不是 Java 6 字节码")
            out.writestr(f.name, code)
    return jar
