package tomato.test;

public class NestedInitializationTest {
    private static final ThreadLocal<Integer> local = new ThreadLocal<>();
    private static int calls;

    private static class Outer {
        static final Thread owner = Thread.currentThread();
        static final int value = Inner.read() + 1;
    }

    private static class Inner {
        static final int[] values = {local.get(), 0};
        static {
            calls++;
            try {
                values[1] = 1 / values[1];
            } catch (ArithmeticException expected) {
                if (Outer.owner == Thread.currentThread()) values[1] = 1;
            }
        }

        static int read() { return values[0] + values[1]; }
    }

    public static int test() {
        local.set(40);
        try {
            return Outer.value == 42 && Inner.read() == 41 && calls == 1
                    && Outer.owner == Thread.currentThread() ? Result.SUCCESS : Result.FAILED;
        } finally {
            local.remove();
        }
    }

    public static void main(String[] args) {
        if (Result.report("NestedInitializationTest", test()) != Result.SUCCESS) throw new AssertionError();
    }
}
