package tomato.test;

public class NullPutFieldTest {
    private int value;

    public static int test() {
        NullPutFieldTest target = null;
        try {
            target.value = 11;
            return Result.FAILED;
        } catch (NullPointerException expected) {
            target = new NullPutFieldTest();
        }
        target.value = 22;
        return target.value == 22 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
