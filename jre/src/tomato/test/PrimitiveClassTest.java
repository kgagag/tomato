package tomato.test;

public class PrimitiveClassTest {
    public static int test() {
        if (int.class.isInstance(42) || !int.class.isAssignableFrom(int.class)
                || long.class.isAssignableFrom(int.class) || Object.class.isAssignableFrom(int.class)
                || int[].class.isAssignableFrom(long[].class)) return Result.FAILED;
        try {
            String.class.isAssignableFrom(null);
            return Result.FAILED;
        } catch (NullPointerException expected) {
            return String.class.cast(null) == null ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
