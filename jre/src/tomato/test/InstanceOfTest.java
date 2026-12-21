package tomato.test;

public class InstanceOfTest {
    private static int initialized;
    interface Marker {}
    interface SubMarker extends Marker {
        int VALUE = ++initialized;
    }
    static class First implements SubMarker {}
    static class Second implements SubMarker {}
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

    public static int testSharedInterface() {
        // 先用两个类的 Class 对象做反射检查，此时不应执行接口初始化。
        Class<?>[] types = {First.class, Second.class};
        for (Class<?> type : types) {
            if (!Marker.class.isAssignableFrom(type) || Unrelated.class.isAssignableFrom(type)) {
                return Result.FAILED;
            }
        }
        Object value = new Second();
        return value instanceof Marker && value instanceof SubMarker && !(value instanceof First)
                && initialized == 0 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testMixedReceivers() {
        Object[] values = {new Child(), new Object(), new Parent(), null};
        for (int i = 0; i < 16; i++) {
            Object value = values[i % 4];
            boolean expected = i % 2 == 0;
            if ((value instanceof Marker) != expected || (value instanceof Parent) != expected) {
                return Result.FAILED;
            }
        }
        return Result.SUCCESS;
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
        Result.check("InstanceOfTest", testNull(), "testNull");
        Result.check("InstanceOfTest", testHierarchy(), "testHierarchy");
        Result.check("InstanceOfTest", testSharedInterface(), "testSharedInterface");
        Result.check("InstanceOfTest", testMixedReceivers(), "testMixedReceivers");
        Result.check("InstanceOfTest", testArrays(), "testArrays");
    }
}
