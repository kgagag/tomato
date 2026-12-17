package tomato.test;

import java.util.function.Supplier;

public class ThreadLocalTest {
    static class Counter extends ThreadLocal<Integer> {
        int calls;

        protected Integer initialValue() {
            return ++calls;
        }
    }

    public static int test() {
        Counter first = new Counter();
        ThreadLocal<String> second = ThreadLocal.withInitial(new Supplier<String>() {
            public String get() {
                return "fresh";
            }
        });
        if (first.get() != 1 || first.get() != 1 || !"fresh".equals(second.get())) return Result.FAILED;
        first.set(null);
        second.set("changed");
        if (first.get() != null || first.calls != 1) return Result.FAILED;
        first.remove();
        if (first.get() != 2 || !"changed".equals(second.get())) return Result.FAILED;
        second.remove();
        return "fresh".equals(second.get()) ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
