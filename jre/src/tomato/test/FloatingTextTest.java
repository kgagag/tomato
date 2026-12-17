package tomato.test;

public class FloatingTextTest {
    public static int test() {
        return Double.toString(0.125).equals("0.125") && Float.toString(-0.0f).equals("-0.0")
                && Double.toString(0.00001).equals("1.0E-5")
                && Double.toString(Double.POSITIVE_INFINITY).equals("Infinity")
                && Float.toString(Float.NaN).equals("NaN")
                && Double.parseDouble("-1.25e2") == -125.0 && Float.parseFloat("0x1.8p2") == 6f
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
