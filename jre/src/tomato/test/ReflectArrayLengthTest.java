package tomato.test;

import java.lang.reflect.Array;

public class ReflectArrayLengthTest {
    public static int test() {
        if (Array.getLength(new int[0]) != 0 || Array.getLength(new String[3]) != 3
                || Array.getLength(new long[2][4]) != 2) return Result.FAILED;
        try {
            Array.getLength("not an array");
            return Result.FAILED;
        } catch (IllegalArgumentException expected) {
            try {
                Array.getLength(null);
                return Result.FAILED;
            } catch (NullPointerException missing) {
                return Result.SUCCESS;
            }
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
