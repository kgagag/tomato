package tomato.test;

import java.lang.reflect.Constructor;
import java.lang.reflect.Modifier;

public class ReflectConstructorTest {
    static class Sample {
        private Sample(String name, int[] values) throws java.io.IOException {}
    }

    public static int test() {
        try {
            Constructor<?> ctor = Sample.class.getDeclaredConstructor(String.class, int[].class);
            return Modifier.isPrivate(ctor.getModifiers()) && ctor.getDeclaringClass() == Sample.class
                    && ctor.getParameterCount() == 2 && ctor.getParameterTypes()[1] == int[].class
                    && ctor.getExceptionTypes().length == 1 && ctor.getExceptionTypes()[0] == java.io.IOException.class
                    && Sample.class.getDeclaredConstructors().length == 1
                    ? Result.SUCCESS : Result.FAILED;
        } catch (NoSuchMethodException e) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
