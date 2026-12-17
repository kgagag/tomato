package tomato.test;

public class MathTest {
    public static int test() {
        double distance = Math.hypot(3.0, 4.0);
        return distance == 5.0 && Math.sqrt(81.0) == 9.0 && Math.cbrt(-8.0) == -2.0
                && Math.pow(-2.0, 3.0) == -8.0 && Math.pow(4.0, -0.5) == 0.5
                && Math.abs(Math.exp(Math.log(37.0)) - 37.0) < 1e-12
                && Math.log10(1000.0) == 3.0 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
