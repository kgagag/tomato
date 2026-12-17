package tomato.test;

import java.util.regex.Matcher;
import java.util.regex.Pattern;

public class MatcherTest {
    public static int test() {
        Matcher m = Pattern.compile("(?<key>\\w+)=(\\d+)").matcher("x=42; y=8");
        if (!m.find() || m.start() != 0 || m.end() != 4 || !m.group("key").equals("x")
                || !m.group(2).equals("42") || m.groupCount() != 2) return Result.FAILED;
        if (!m.find() || m.start() != 6 || !m.group(2).equals("8") || m.find()) return Result.FAILED;
        return m.reset().region(6, 9).matches() && m.group(1).equals("y")
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
