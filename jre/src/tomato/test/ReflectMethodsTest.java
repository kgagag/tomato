package tomato.test;

import java.lang.reflect.Method;
import java.lang.reflect.Modifier;

public class ReflectMethodsTest {
    static class Sample {
        static long sum(int a, long b) throws java.io.IOException, InterruptedException { return a + b; }
        static int sum(int a, int b) { return a + b; }
    }

    public static int test() {
        try {
            Method m = Sample.class.getDeclaredMethod("sum", int.class, long.class);
            return m.getReturnType() == long.class && m.getDeclaringClass() == Sample.class
                    && Modifier.isStatic(m.getModifiers()) && m.getParameterTypes()[1] == long.class
                    && m.getExceptionTypes().length == 2 && m.getExceptionTypes()[0] == java.io.IOException.class
                    && m.getExceptionTypes()[1] == InterruptedException.class
                    && Sample.class.getDeclaredMethods().length == 2
                    ? Result.SUCCESS : Result.FAILED;
        } catch (NoSuchMethodException e) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
