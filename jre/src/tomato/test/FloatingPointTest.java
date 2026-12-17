package tomato.test;

public class FloatingPointTest {
    public static int testDivision() {
        double value = 7.5;
        double divisor = 2.5;
        return value / divisor == 3.0 && 1.0 / divisor == 0.4
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testNegation() {
        float f = 1.25f;
        double d = -2.75;
        float fZero = 0.0f;
        double dZero = 0.0;
        return -f == -1.25f && -d == 2.75
                && 1.0f / -fZero == Float.NEGATIVE_INFINITY
                && 1.0 / -dZero == Double.NEGATIVE_INFINITY
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testRemainder() {
        float f = -5.5f;
        double d = 5.5;
        return f % 2.25f == -1.0f && d % 2.25 == 1.0
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (testDivision() != Result.SUCCESS) throw new AssertionError("testDivision");
        if (testNegation() != Result.SUCCESS) throw new AssertionError("testNegation");
        if (testRemainder() != Result.SUCCESS) throw new AssertionError("testRemainder");
    }
}
