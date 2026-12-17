package tomato.test;

public class ArrayClassTest {
    public static int testClassIdentity() {
        Object[] objects = new Object[1];
        Class<?> type = objects.getClass();
        return type == Object[].class && type == new Object[0].getClass()
                && new int[1].getClass() == int[].class
                && String.class.getClass() == Class.class
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testArrayRank() {
        int[][] matrix = new int[2][];
        Object[][][] refs = new Object[2][][];
        return matrix.getClass() == int[][].class && refs.getClass() == Object[][][].class
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testCopyOf() {
        Object[] src = {new Object(), null};
        Object[] copy = java.util.Arrays.copyOf(src, 3);
        return copy.getClass() == Object[].class && copy.length == 3
                && copy[0] == src[0] && copy[1] == null && copy[2] == null
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (testClassIdentity() != Result.SUCCESS) throw new AssertionError("testClassIdentity");
        if (testArrayRank() != Result.SUCCESS) throw new AssertionError("testArrayRank");
        if (testCopyOf() != Result.SUCCESS) throw new AssertionError("testCopyOf");
    }
}
