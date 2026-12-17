package tomato.test;

public class StringBuilderTest {
    public static int test() {
        StringBuilder builder = new StringBuilder(2);
        builder.append("cat").append(12).insert(3, ':');
        builder.deleteCharAt(0).replace(0, 2, "dog");
        String saved = builder.toString();
        builder.reverse();
        return saved.equals("dog:12") && builder.toString().equals("21:god")
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
