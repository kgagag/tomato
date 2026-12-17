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

    public static void main(String[] args) throws InterruptedException {
        if (testLambda() != Result.SUCCESS) throw new AssertionError("lambda");
        if (testCapture() != Result.SUCCESS) throw new AssertionError("capture");
        if (testWide() != Result.SUCCESS) throw new AssertionError("wide");
        if (testBound() != Result.SUCCESS) throw new AssertionError("bound");
        if (testUnbound() != Result.SUCCESS) throw new AssertionError("unbound");
        if (testBoxing() != Result.SUCCESS) throw new AssertionError("boxing");
        if (testConstructor() != Result.SUCCESS) throw new AssertionError("constructor");
        if (testDiscard() != Result.SUCCESS) throw new AssertionError("discard");
        if (testDefaultMethod() != Result.SUCCESS) throw new AssertionError("default");
        if (testException() != Result.SUCCESS) throw new AssertionError("exception");
        if (testMarkers() != Result.SUCCESS) throw new AssertionError("markers");
        if (testBridges() != Result.SUCCESS) throw new AssertionError("testBridges");
        if (testCast() != Result.SUCCESS) throw new AssertionError("testCast");
        if (testWiden() != Result.SUCCESS) throw new AssertionError("testWiden");
        if (testInitialization() != Result.SUCCESS) throw new AssertionError("testInitialization");
        if (testComparator() != Result.SUCCESS) throw new AssertionError("testComparator");
        if (testGc() != Result.SUCCESS) throw new AssertionError("gc");
        if (testThread() != Result.SUCCESS) throw new AssertionError("thread");
    }
}
