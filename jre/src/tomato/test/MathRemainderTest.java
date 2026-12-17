package tomato.test;

public class MathRemainderTest {
    public static int test() {
        return Math.IEEEremainder(5.0, 2.0) == 1.0 && Math.IEEEremainder(7.0, 2.0) == -1.0
                && Math.IEEEremainder(-7.0, -2.0) == 1.0 && Math.IEEEremainder(4.0, 3.0) == 1.0
                && Math.IEEEremainder(3.0, Double.POSITIVE_INFINITY) == 3.0
                && Double.isNaN(Math.IEEEremainder(3.0, 0.0))
                && Double.doubleToRawLongBits(Math.IEEEremainder(-6.0, 3.0)) == Long.MIN_VALUE
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
