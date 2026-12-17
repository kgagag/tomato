package tomato.test;

public class NumericConversionTest {
    public static int testIntegerToDouble() {
        int value = -16777217;
        return (double) value == -16777217.0 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testFraction() {
        float f = -3.75f;
        double d = 2.25;
        return (double) f == -3.75 && (float) d == 2.25f
                && (int) f == -3 && (long) d == 2L
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testSaturation() {
        float f = Float.POSITIVE_INFINITY;
        double d = Double.NEGATIVE_INFINITY;
        double nan = Double.NaN;
        return (int) f == Integer.MAX_VALUE && (int) d == Integer.MIN_VALUE
                && (long) f == Long.MAX_VALUE && (long) d == Long.MIN_VALUE
                && (int) nan == 0 && (long) nan == 0
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (testIntegerToDouble() != Result.SUCCESS) throw new AssertionError("testIntegerToDouble");
        if (testFraction() != Result.SUCCESS) throw new AssertionError("testFraction");
        if (testSaturation() != Result.SUCCESS) throw new AssertionError("testSaturation");
    }
}
