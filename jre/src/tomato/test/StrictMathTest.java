package tomato.test;

public class StrictMathTest {
    private static boolean close(double a, double b) {
        return Math.abs(a - b) < 1e-14;
    }

    public static int test() {
        double angle = StrictMath.PI / 6;
        double x = StrictMath.cos(angle);
        double y = StrictMath.sin(angle);
        return close(y, 0.5) && close(StrictMath.atan2(y, x), angle)
                && close(StrictMath.asin(y), angle) && close(StrictMath.acos(x), angle)
                && close(StrictMath.atan(StrictMath.tan(angle)), angle)
                && close(StrictMath.sinh(angle) / StrictMath.cosh(angle), StrictMath.tanh(angle))
                && close(StrictMath.log1p(StrictMath.expm1(angle)), angle)
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
