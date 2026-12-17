package tomato.test;

public class StringTest {
    public static int test() {
        String s = "  tomato:红:42  ".trim();
        int first = s.indexOf(':');
        int last = s.lastIndexOf(':');
        return s.startsWith("tomato") && s.endsWith("42") && s.contains("红")
                && s.substring(first + 1, last).equals("红")
                && s.replace(':', '-').equals("tomato-红-42")
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
