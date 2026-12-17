package tomato.test;

import java.lang.reflect.Method;

public class ReflectDispatchTest {
    public static class Base {
        public long add(long x, double y) { return x + (long) y; }
    }

    public static class Child extends Base {
        public long add(long x, double y) { return super.add(x, y) + 1; }
    }

    public static int test() {
        try {
            Method add = Base.class.getMethod("add", long.class, double.class);
            Object value = add.invoke(new Child(), 40, 1.0f);
            Method sqrt = Math.class.getMethod("sqrt", double.class);
            return Long.valueOf(42).equals(value) && Double.valueOf(3).equals(sqrt.invoke(null, 9))
                    ? Result.SUCCESS : Result.FAILED;
        } catch (ReflectiveOperationException failure) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
