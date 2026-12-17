package tomato.test;

public class IntegerCacheTest {
    public static int test() {
        for (int i = -128; i <= 127; i++) {
            Integer a = Integer.valueOf(i);
            Integer b = i;
            if (a != b || a.intValue() != i) return Result.FAILED;
        }
        return Result.SUCCESS;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError("test");
    }
}
