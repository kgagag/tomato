package tomato.test;

import java.lang.reflect.Method;

public class ReflectDispatchTest {
    public static class Base {
        public long add(long x, double y) { return x + (long) y; }
    }

    public static class Child extends Base {
        public long add(long x, double y) { return super.add(x, y) + 1; }
    }

    public interface Operation {
        long sum(long x, double y, int[] values, String text);
    }

    public static long calculate(Operation op, int[] values, String text) {
        return op.sum(10L, 2.0, values, text);
    }

    public static int testRepeatedCallback() throws ReflectiveOperationException {
        Method method = ReflectDispatchTest.class.getMethod(
                "calculate", Operation.class, int[].class, String.class);
        Operation op = (x, y, values, text) -> x + (long) y + values[0] + text.length();
        for (int i = 0; i < 3; i++) {
            Object result = method.invoke(null, op, new int[] {i}, "abc");
            if (!Long.valueOf(15 + i).equals(result)) return Result.FAILED;
        }
        return Result.SUCCESS;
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

    public static void main(String[] args) throws ReflectiveOperationException {
        Result.check("ReflectDispatchTest", test());
        Result.check("ReflectDispatchTest", testRepeatedCallback());
    }
}
