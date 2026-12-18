package tomato.test;

import java.io.Serializable;
import java.util.function.*;

public class InvokeDynamicTest {
    static class Box {
        int value;
        Box(int value) { this.value = value; }
        int add(int delta) { return value += delta; }
        IntSupplier reader() { return () -> value; }
    }

    public static int testLambda() {
        IntBinaryOperator subtract = (a, b) -> a - b;
        return subtract.applyAsInt(42, 2) == 40 ? Result.SUCCESS : Result.FAILED;
    }

    // 两个重载方法的 invokedynamic 都在 pc = 0，各自链接到不同的实现。
    static IntUnaryOperator operation(int ignored) { return x -> x + 1; }
    static IntUnaryOperator operation(long ignored) { return x -> x - 1; }

    public static int testOverloadedSites() {
        for (int n = 0; n < 4; n++) {
            if (operation(n).applyAsInt(n) != n + 1 || operation((long) n).applyAsInt(n) != n - 1) {
                return Result.FAILED;
            }
        }
        return Result.SUCCESS;
    }

    static IntUnaryOperator adder(int n) {
        return x -> x + n;
    }

    public static int testCapture() {
        // 同一条 invokedynamic 链接一次，每次执行的捕获值独立。
        IntUnaryOperator one = adder(1);
        IntUnaryOperator two = adder(2);
        return one.getClass() == two.getClass() && two.applyAsInt(40) == 42
                && one.applyAsInt(40) == 41 ? Result.SUCCESS : Result.FAILED;
    }

    interface Mixed {
        double apply(long x, double y, int z);
    }

    static Mixed mixed(long n, double d) {
        return (x, y, z) -> (n - x) * d + y + z;
    }

    public static int testWide() {
        Mixed operation = mixed(4294967300L, 1.5);
        return operation.apply(4294967296L, 0.25, 2) == 8.25 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testBound() {
        Box box = new Box(40);
        IntSupplier reader = box.reader();
        IntUnaryOperator add = box::add;
        return add.applyAsInt(2) == 42 && reader.getAsInt() == 42 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testUnbound() {
        ToIntFunction<String> length = String::length;
        ToIntFunction<CharSequence> size = CharSequence::length;
        return length.applyAsInt("tomato") == 6 && size.applyAsInt("java") == 4
                ? Result.SUCCESS : Result.FAILED;
    }

    static int twice(int value) { return value * 2; }

    public static int testBoxing() {
        Function<Integer, Integer> f = InvokeDynamicTest::twice;
        return f.apply(21) == 42 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testConstructor() {
        IntFunction<Box> make = Box::new;
        IntFunction<String[]> array = String[]::new;
        return make.apply(42).value == 42 && array.apply(7).length == 7
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testDiscard() {
        Box box = new Box(39);
        IntConsumer increment = box::add;
        increment.accept(3);
        return box.value == 42 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testDefaultMethod() {
        IntUnaryOperator next = x -> x + 1;
        return next.andThen(next).applyAsInt(40) == 42 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testException() {
        RuntimeException problem = new IllegalStateException("lambda");
        Runnable r = () -> { throw problem; };
        try {
            r.run();
            return Result.FAILED;
        } catch (IllegalStateException ex) {
            return ex == problem ? Result.SUCCESS : Result.FAILED;
        }
    }

    interface Marker {}

    public static int testMarkers() {
        IntSupplier read = (IntSupplier & Marker & Serializable) () -> 42;
        return read instanceof Marker && read instanceof Serializable && read.getAsInt() == 42
                ? Result.SUCCESS : Result.FAILED;
    }

    interface General { Object get(); }
    interface Specific { String get(); }

    public static int testBridges() {
        General value = (General & Specific) () -> "bridge";
        return value.get().equals("bridge") && ((Specific) value).get().equals("bridge")
                ? Result.SUCCESS : Result.FAILED;
    }

    @SuppressWarnings({"rawtypes", "unchecked"})
    public static int testCast() {
        Function<String, Integer> length = String::length;
        Function raw = length;
        try {
            raw.apply(42);
            return Result.FAILED;
        } catch (ClassCastException expected) {
            return Result.SUCCESS;
        }
    }

    static long plusOne(long value) { return value + 1; }

    public static int testWiden() {
        IntToDoubleFunction f = InvokeDynamicTest::plusOne;
        return f.applyAsDouble(41) == 42.0 ? Result.SUCCESS : Result.FAILED;
    }

    private static int calls;
    static class Lazy {
        static { calls++; }
        static int read() { return calls; }
    }

    public static int testInitialization() {
        IntSupplier read = Lazy::read;
        return calls == 0 && read.getAsInt() == 1 && read.getAsInt() == 1
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testComparator() {
        java.util.Comparator<String> byLength = java.util.Comparator.comparingInt(String::length);
        return byLength.compare("ab", "c") > 0 && byLength.compare("ab", "cd") == 0
                ? Result.SUCCESS : Result.FAILED;
    }

    static IntSupplier retain(int[] values) {
        return () -> values[0];
    }

    public static int testGc() {
        IntSupplier read = retain(new int[]{42});
        FullGcTest.churn();
        return read.getAsInt() == 42 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testThread() throws InterruptedException {
        int[] values = new int[2];
        Thread a = new Thread(() -> values[0] = 40);
        Thread b = new Thread(() -> values[1] = 2);
        a.start();
        b.start();
        a.join();
        b.join();
        return values[0] + values[1] == 42 ? Result.SUCCESS : Result.FAILED;
    }

    private static void check(String name, int result) {
        if (Result.report("InvokeDynamicTest", result) != Result.SUCCESS) throw new AssertionError(name);
    }

    public static void main(String[] args) throws InterruptedException {
        check("testLambda", testLambda());
        check("testOverloadedSites", testOverloadedSites());
        check("testCapture", testCapture());
        check("testWide", testWide());
        check("testBound", testBound());
        check("testUnbound", testUnbound());
        check("testBoxing", testBoxing());
        check("testConstructor", testConstructor());
        check("testDiscard", testDiscard());
        check("testDefaultMethod", testDefaultMethod());
        check("testException", testException());
        check("testMarkers", testMarkers());
        check("testBridges", testBridges());
        check("testCast", testCast());
        check("testWiden", testWiden());
        check("testInitialization", testInitialization());
        check("testComparator", testComparator());
        check("testGc", testGc());
        check("testThread", testThread());
    }
}
