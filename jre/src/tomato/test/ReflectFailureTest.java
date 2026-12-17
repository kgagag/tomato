package tomato.test;

import java.lang.reflect.Method;
import java.lang.reflect.InvocationTargetException;

public class ReflectFailureTest {
    public static void fail(int value) { throw new IllegalStateException("target"); }

    public static int test() {
        try {
            Method method = ReflectFailureTest.class.getMethod("fail", int.class);
            try {
                method.invoke(null, 3L);
                return Result.FAILED;
            } catch (IllegalArgumentException expected) {}
            method.invoke(null, 3);
            return Result.FAILED;
        } catch (InvocationTargetException expected) {
            Throwable cause = expected.getCause();
            return cause instanceof IllegalStateException && "target".equals(cause.getMessage())
                    ? Result.SUCCESS : Result.FAILED;
        } catch (ReflectiveOperationException failure) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
