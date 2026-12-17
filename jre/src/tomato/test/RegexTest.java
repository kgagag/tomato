package tomato.test;

import java.util.regex.Pattern;

public class RegexTest {
    public static int test() {
        Pattern p = Pattern.compile("([a-z]+)-(\\d+)", Pattern.CASE_INSENSITIVE);
        return p.matcher("Tomato-8").matches() && !p.matcher("Tomato-").matches()
                && "abc-12".matches("[a-z]{3}-\\d{2}") ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
