package tomato.test;

public class ArrayStoreTest {
    public static int test() {
        Object[] words = new String[]{"before"};
        try {
            words[0] = new Object();
            return Result.FAILED;
        } catch (ArrayStoreException expected) {
            if (!"before".equals(words[0])) return Result.FAILED;
        }
        try {
            words[1] = new Object();
            return Result.FAILED;
        } catch (ArrayIndexOutOfBoundsException expected) {
            words[0] = null;
            return words[0] == null ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
