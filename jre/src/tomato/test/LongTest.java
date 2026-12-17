package tomato.test;

public class LongTest {
    public static int test() {
        long value = Long.parseLong("7fffffffffffffff", 16);
        return value == Long.MAX_VALUE && Long.reverseBytes(0x0102030405060708L) == 0x0807060504030201L
                && Long.toString(Long.MIN_VALUE).equals("-9223372036854775808")
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
