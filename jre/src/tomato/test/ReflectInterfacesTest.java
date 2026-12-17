package tomato.test;

import java.io.Serializable;

public class ReflectInterfacesTest {
    abstract static class Sample implements Runnable, Serializable {}

    public static int test() {
        Class<?>[] types = Sample.class.getInterfaces();
        if (types.length != 2 || types[0] != Runnable.class || types[1] != Serializable.class) {
            return Result.FAILED;
        }
        types[0] = null;
        Class<?>[] array = int[][].class.getInterfaces();
        return Sample.class.getInterfaces()[0] == Runnable.class && array.length == 2
                && array[0] == Cloneable.class && array[1] == Serializable.class
                && int.class.getInterfaces().length == 0 && Runnable.class.getSuperclass() == null
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
