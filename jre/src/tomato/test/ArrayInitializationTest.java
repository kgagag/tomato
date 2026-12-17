package tomato.test;

public class ArrayInitializationTest {
    static boolean initialized;
    interface Marker {}
    static class Parent {}
    static class Cold extends Parent implements Marker {
        static { initialized = true; }
    }

    public static int test() {
        Object[] vector = new Cold[1];
        Object[] copy = vector.clone();
        Object[][] matrix = new Cold[1][2];
        if (Cold[].class.getComponentType() != Cold.class || matrix.getClass().getComponentType() != Cold[].class) {
            return Result.FAILED;
        }
        if (initialized || copy.getClass() != Cold[].class || !(copy instanceof Parent[])
                || !(matrix instanceof Marker[][]) || matrix[0].getClass() != Cold[].class) return Result.FAILED;
        try {
            vector[0] = new Parent();
            return Result.FAILED;
        } catch (ArrayStoreException expected) {
            if (initialized) return Result.FAILED;
            vector[0] = new Cold();
            return initialized && vector[0] instanceof Marker ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
