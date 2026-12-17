package tomato.test;

public class ArrayCopyTest {
    private static boolean rejectsRange(int[] src, int start, int[] dst, int dest, int count) {
        try {
            System.arraycopy(src, start, dst, dest, count);
            return false;
        } catch (IndexOutOfBoundsException expected) {
            return true;
        }
    }

    public static int testOverlap() {
        int[] a = {1, 2, 3, 4};
        System.arraycopy(a, 0, a, 1, 3);
        if (a[0] != 1 || a[1] != 1 || a[2] != 2 || a[3] != 3) return Result.FAILED;
        System.arraycopy(a, 1, a, 0, 3);
        return a[0] == 1 && a[1] == 2 && a[2] == 3 && a[3] == 3
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testNullElements() {
        Object item = new Object();
        Object[] src = {null, item};
        Object[] dst = {item, null};
        System.arraycopy(src, 0, dst, 0, 2);
        return dst[0] == null && dst[1] == item ? Result.SUCCESS : Result.FAILED;
    }

    public static int testBounds() {
        int[] a = {1, 2};
        int[] b = {3, 4};
        System.arraycopy(a, 2, b, 2, 0);
        return rejectsRange(a, -1, b, 0, 1) && rejectsRange(a, 0, b, -1, 1)
                && rejectsRange(a, 0, b, 0, -1) && rejectsRange(a, 0, b, 1, 2)
                && rejectsRange(a, 1, b, 0, Integer.MAX_VALUE)
                && b[0] == 3 && b[1] == 4 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testInvalidArrays() {
        int[] a = {1};
        int caught = 0;
        try {
            System.arraycopy(null, 0, a, 0, 0);
        } catch (NullPointerException expected) {
            caught++;
        }
        try {
            System.arraycopy(a, 0, null, 0, 0);
        } catch (NullPointerException expected) {
            caught++;
        }
        try {
            System.arraycopy(new Object(), 0, a, 0, 0);
        } catch (ArrayStoreException expected) {
            caught++;
        }
        try {
            System.arraycopy(new float[1], 0, a, 0, 1);
        } catch (ArrayStoreException expected) {
            caught++;
        }
        try {
            System.arraycopy(a, 0, new Object[1], 0, 1);
        } catch (ArrayStoreException expected) {
            caught++;
        }
        return caught == 5 && a[0] == 1 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (testOverlap() != Result.SUCCESS) throw new AssertionError("testOverlap");
        if (testNullElements() != Result.SUCCESS) throw new AssertionError("testNullElements");
        if (testBounds() != Result.SUCCESS) throw new AssertionError("testBounds");
        if (testInvalidArrays() != Result.SUCCESS) throw new AssertionError("testInvalidArrays");
    }
}
