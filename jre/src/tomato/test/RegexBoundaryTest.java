package tomato.test;

import java.util.regex.Matcher;
import java.util.regex.Pattern;

public class RegexBoundaryTest {
    public static int test() {
        Matcher zero = Pattern.compile("(?=a)").matcher("aa");
        if (!zero.find() || zero.start() != zero.end() || !zero.find() || zero.start() != 1
                || zero.find()) return Result.FAILED;
        return "tomato tomato".matches("(\\w+) \\1")
                && "中🍅".matches("..") && !"aaaa".matches("a++a")
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
