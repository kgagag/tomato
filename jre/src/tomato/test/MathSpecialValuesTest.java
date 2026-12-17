package tomato.test;

public class MathSpecialValuesTest {
    public static int test() {
        return Double.isNaN(StrictMath.pow(1.0, Double.NaN))
                && Double.isNaN(StrictMath.pow(-1.0, Double.POSITIVE_INFINITY))
                && StrictMath.pow(Double.NaN, 0.0) == 1.0
                && Double.isNaN(Math.sqrt(-1.0)) && Math.log(0.0) == Double.NEGATIVE_INFINITY
                && Double.doubleToRawLongBits(StrictMath.sqrt(-0.0)) == Long.MIN_VALUE
                && Math.hypot(Double.NaN, Double.POSITIVE_INFINITY) == Double.POSITIVE_INFINITY
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
