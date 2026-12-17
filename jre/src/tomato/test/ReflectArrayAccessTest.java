package tomato.test;

import java.lang.reflect.Array;

public class ReflectArrayAccessTest {
    public static int test() {
        int[] values = (int[]) Array.newInstance(int.class, 2);
        Array.set(values, 0, (byte) -7);
        Array.setChar(values, 1, 'A');
        if (Array.getLong(values, 0) != -7 || !Integer.valueOf(65).equals(Array.get(values, 1))) {
            return Result.FAILED;
        }
        int[][] rows = new int[1][];
        Array.set(rows, 0, values);
        if (Array.get(rows, 0) != values) return Result.FAILED;
        try {
            Array.set(rows, 0, new long[0]);
            return Result.FAILED;
        } catch (IllegalArgumentException expected) {}
        try {
            Array.set(values, 0, 8L);
            return Result.FAILED;
        } catch (IllegalArgumentException expected) {}
        try {
            Array.get(values, 2);
            return Result.FAILED;
        } catch (ArrayIndexOutOfBoundsException expected) {
            return Result.SUCCESS;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
