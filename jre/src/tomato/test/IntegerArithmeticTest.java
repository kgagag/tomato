package tomato.test;

public class IntegerArithmeticTest {
    public static int testZeroDivisor() {
        int zero = 0;
        int caught = 0;
        try {
            int x = 7 / zero;
        } catch (ArithmeticException expected) {
            caught++;
        }
        try {
            long x = 7L / zero;
        } catch (ArithmeticException expected) {
            caught++;
        }
        try {
            int x = 7 % zero;
        } catch (ArithmeticException expected) {
            caught++;
        }
        try {
            long x = 7L % zero;
        } catch (ArithmeticException expected) {
            caught++;
        }
        return caught == 4 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testDivisionOverflow() {
        int i = Integer.MIN_VALUE;
        long l = Long.MIN_VALUE;
        return i / -1 == i && i % -1 == 0 && l / -1 == l && l % -1 == 0
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testWraparound() {
        int i = Integer.MIN_VALUE;
        long l = Long.MIN_VALUE;
        int n = Integer.MAX_VALUE;
        n++;
        return -i == i && -l == l && i - 1 == Integer.MAX_VALUE
                && l - 1 == Long.MAX_VALUE && n == i
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testIntShifts() {
        int x = -8;
        int one = 1;
        return (x >> 33) == -4 && (x >>> 34) == 0x3ffffffe
                && (one << -1) == Integer.MIN_VALUE && (x >>> 32) == x
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testLongShifts() {
        long x = -8;
        long one = 1;
        return (x >>> 1) == 0x7ffffffffffffffcL && (x >> 65) == -4
                && (one << -1) == Long.MIN_VALUE && (x >>> 64) == x
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (testZeroDivisor() != Result.SUCCESS) throw new AssertionError("testZeroDivisor");
        if (testDivisionOverflow() != Result.SUCCESS) throw new AssertionError("testDivisionOverflow");
        if (testWraparound() != Result.SUCCESS) throw new AssertionError("testWraparound");
        if (testIntShifts() != Result.SUCCESS) throw new AssertionError("testIntShifts");
        if (testLongShifts() != Result.SUCCESS) throw new AssertionError("testLongShifts");
    }
}
