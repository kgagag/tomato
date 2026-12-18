package tomato.test;

import java.lang.reflect.Constructor;
import java.lang.reflect.Modifier;
import java.lang.reflect.Parameter;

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

    public static int testParameters() {
        try {
            Constructor<?> ctor = Sample.class.getDeclaredConstructor(String.class, int[].class);
            Parameter[] params = ctor.getParameters();
            return params.length == 2 && params[0].getType() == String.class
                    && params[1].getType() == int[].class && params[1].getDeclaringExecutable() == ctor
                    && (params[1].isNamePresent() || "arg1".equals(params[1].getName()))
                    ? Result.SUCCESS : Result.FAILED;
        } catch (NoSuchMethodException e) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        Result.check("ReflectConstructorTest", test());
        Result.check("ReflectConstructorTest", testParameters(), "testParameters");
    }
}
