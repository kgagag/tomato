package tomato.test;

public class StringBufferTest {
    public static int test() {
        StringBuffer buffer = new StringBuffer();
        buffer.append("a").append("b").append(42);
        String first = buffer.toString();
        buffer.setCharAt(1, 'B');
        buffer.setLength(3);
        return first.equals("ab42") && buffer.toString().equals("aB4")
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
