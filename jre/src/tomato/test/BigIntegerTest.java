package tomato.test;

import java.math.BigInteger;

public class BigIntegerTest {
    public static int test() {
        BigInteger a = new BigInteger("18446744073709551616");
        BigInteger b = BigInteger.valueOf(3);
        BigInteger[] parts = a.divideAndRemainder(b);
        return a.bitLength() == 65 && parts[1].equals(BigInteger.ONE)
                && parts[0].multiply(b).add(parts[1]).equals(a)
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
