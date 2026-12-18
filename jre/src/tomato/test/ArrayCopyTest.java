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

    public static int testNarrowPrimitives() {
        boolean[] flags = {false, true, false};
        byte[] bytes = {1, 2, 3};
        char[] chars = {'a', 'b', 'c'};
        short[] shorts = {4, 5, 6};
        System.arraycopy(flags, 1, flags, 0, 2);
        System.arraycopy(new byte[]{0, -128}, 1, bytes, 1, 1);
        System.arraycopy(new char[]{'中'}, 0, chars, 1, 1);
        System.arraycopy(new short[]{-32000}, 0, shorts, 1, 1);
        return flags[0] && !flags[1] && !flags[2]
                && bytes[0] == 1 && bytes[1] == -128 && bytes[2] == 3
                && chars[0] == 'a' && chars[1] == '中' && chars[2] == 'c'
                && shorts[0] == 4 && shorts[1] == -32000 && shorts[2] == 6
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testWidePrimitives() {
        long[] longs = {1L, 0x1122334455667788L, -1L, 4L};
        double[] doubles = {2.5, 3.5, 4.5};
        float[] floats = {1.0f, 2.0f};
        System.arraycopy(longs, 1, longs, 2, 2);
        System.arraycopy(new double[]{0, -1.25}, 1, doubles, 1, 1);
        System.arraycopy(new float[]{-0.0f}, 0, floats, 1, 1);
        return longs[2] == 0x1122334455667788L && longs[3] == -1L
                && doubles[0] == 2.5 && doubles[1] == -1.25 && doubles[2] == 4.5
                && floats[0] == 1.0f && 1.0f / floats[1] == Float.NEGATIVE_INFINITY
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testCopyRows() {
        int[][] rows = {{1}, {2}, {3}};
        int[] first = rows[0];
        System.arraycopy(rows, 0, rows, 1, 2);
        first[0] = 9;
        return rows[1] == first && rows[1][0] == 9 && rows[2][0] == 2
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
        Result.check("ArrayCopyTest", testOverlap(), "testOverlap");
        Result.check("ArrayCopyTest", testNarrowPrimitives(), "testNarrowPrimitives");
        Result.check("ArrayCopyTest", testWidePrimitives(), "testWidePrimitives");
        Result.check("ArrayCopyTest", testCopyRows(), "testCopyRows");
        Result.check("ArrayCopyTest", testNullElements(), "testNullElements");
        Result.check("ArrayCopyTest", testBounds(), "testBounds");
        Result.check("ArrayCopyTest", testInvalidArrays(), "testInvalidArrays");
    }
}
