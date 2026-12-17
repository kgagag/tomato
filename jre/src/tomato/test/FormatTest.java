package tomato.test;

public class FormatTest {
    public static int test() {
        return String.format("%s=%03d", "foo", 7).equals("foo=007") ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
