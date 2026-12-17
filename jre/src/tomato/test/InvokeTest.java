package tomato.test;

import java.lang.reflect.Method;

public class InvokeTest {
    public static int plus(int a, int b) { return a + b; }

    public static int test() {
        try {
            Method m = InvokeTest.class.getDeclaredMethod("plus", int.class, int.class);
            return m.invoke(null, 40, 2).equals(42) ? Result.SUCCESS : Result.FAILED;
        } catch (ReflectiveOperationException failure) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
