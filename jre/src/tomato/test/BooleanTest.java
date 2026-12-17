package tomato.test;

public class BooleanTest {
    public static int test() {
        return Boolean.parseBoolean("TrUe") && !Boolean.parseBoolean(null)
                && Boolean.valueOf("false") == Boolean.FALSE && Boolean.logicalXor(true, false)
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
