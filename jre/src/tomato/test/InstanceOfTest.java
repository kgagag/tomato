package tomato.test;

public class InstanceOfTest {
    private static int initialized;
    interface Marker {}
    static class Parent implements Marker {}
    static class Child extends Parent {}
    static class Unrelated {
        static { initialized++; }
    }

    public static int testNull() {
        Object value = null;
        return !(value instanceof Object) && !(value instanceof int[])
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testHierarchy() {
        Object value = new Child();
        return value instanceof Child && value instanceof Parent && value instanceof Marker
                && !(value instanceof Unrelated) && initialized == 0
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testArrays() {
        Object a = new int[3];
        Object b = new int[1][];
        Object c = new Object[2];
        return a instanceof int[] && !(a instanceof long[]) && !(a instanceof Object[])
                && a instanceof Cloneable && a instanceof java.io.Serializable
                && b instanceof int[][] && b instanceof Object[] && !(b instanceof Object[][])
                && c instanceof Object[] && !(c instanceof int[])
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (testNull() != Result.SUCCESS) throw new AssertionError("testNull");
        if (testHierarchy() != Result.SUCCESS) throw new AssertionError("testHierarchy");
        if (testArrays() != Result.SUCCESS) throw new AssertionError("testArrays");
    }
}
