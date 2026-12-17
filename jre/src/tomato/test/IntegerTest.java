package tomato.test;

public class IntegerTest {
    public static int test() {
        if (Integer.parseInt("-ff", 16) != -255 || !Integer.toHexString(-1).equals("ffffffff")) {
            return Result.FAILED;
        }
        try {
            Integer.parseInt("2147483648");
            return Result.FAILED;
        } catch (NumberFormatException expected) {
            return Integer.bitCount(-1) == 32 ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
