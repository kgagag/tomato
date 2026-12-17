package tomato.test;

public class ReflectArrayTest {
    public static int testPrimitiveTypes() {
        double[] d = (double[]) java.lang.reflect.Array.newInstance(double.class, 2);
        long[] l = (long[]) java.lang.reflect.Array.newInstance(long.class, 1);
        d[1] = -1.25;
        l[0] = Long.MAX_VALUE;
        return d.getClass() == double[].class && d[1] == -1.25 && l[0] == Long.MAX_VALUE
                && float[].class.getComponentType() == float.class
                && short.class.isPrimitive() && !int[].class.isPrimitive()
                && !Integer.class.isPrimitive() && int.class.getName().equals("int")
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testReferenceTypes() {
        String[] strings = (String[]) java.lang.reflect.Array.newInstance(String.class, 2);
        strings[0] = "abc";
        int[][] rows = (int[][]) java.lang.reflect.Array.newInstance(int[].class, 1);
        return strings.getClass() == String[].class && strings[0].equals("abc")
                && strings[1] == null && rows.getClass() == int[][].class && rows[0] == null
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testInvalidCreation() {
        int caught = 0;
        try {
            java.lang.reflect.Array.newInstance(null, 1);
        } catch (NullPointerException expected) {
            caught++;
        }
        try {
            java.lang.reflect.Array.newInstance(int.class, -1);
        } catch (NegativeArraySizeException expected) {
            caught++;
        }
        try {
            java.lang.reflect.Array.newInstance(void.class, 1);
        } catch (IllegalArgumentException expected) {
            caught++;
        }
        return caught == 3 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (testPrimitiveTypes() != Result.SUCCESS) throw new AssertionError("testPrimitiveTypes");
        if (testReferenceTypes() != Result.SUCCESS) throw new AssertionError("testReferenceTypes");
        if (testInvalidCreation() != Result.SUCCESS) throw new AssertionError("testInvalidCreation");
    }
}
