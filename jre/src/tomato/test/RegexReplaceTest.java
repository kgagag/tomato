package tomato.test;

import java.util.regex.Matcher;
import java.util.regex.Pattern;

public class RegexReplaceTest {
    public static int test() {
        String changed = "a:7 b:15".replaceAll("([a-z]):(\\d+)", "$2=$1");
        String literal = "a.b.c".replaceFirst(Pattern.quote("."), Matcher.quoteReplacement("$\\"));
        return changed.equals("7=a 15=b") && literal.equals("a$\\b.c")
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
