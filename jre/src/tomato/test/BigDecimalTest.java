package tomato.test;

import java.math.BigDecimal;
import java.math.RoundingMode;

public class BigDecimalTest {
    public static int test() {
        BigDecimal amount = new BigDecimal("19.95").multiply(new BigDecimal("3"));
        BigDecimal rounded = amount.divide(new BigDecimal("2"), 2, RoundingMode.HALF_UP);
        return rounded.toPlainString().equals("29.93") && rounded.scale() == 2
                && new BigDecimal("0.000000123").toString().equals("1.23E-7")
                && rounded.compareTo(new BigDecimal("29.930")) == 0
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
