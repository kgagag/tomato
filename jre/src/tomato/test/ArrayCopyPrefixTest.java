package tomato.test;

public class ArrayCopyPrefixTest {
    public static int test() {
        Object[] src = {"one", null, new Object(), "four"};
        String[] dst = {"a", "b", "c", "d", "e"};
        try {
            System.arraycopy(src, 0, dst, 1, 4);
            return Result.FAILED;
        } catch (ArrayStoreException expected) {
            return dst[0].equals("a") && dst[1].equals("one") && dst[2] == null
                    && dst[3].equals("d") && dst[4].equals("e") ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
