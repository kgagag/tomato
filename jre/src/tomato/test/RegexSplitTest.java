package tomato.test;

import java.util.Arrays;
import java.util.regex.Pattern;

public class RegexSplitTest {
    public static int test() {
        String line = "a,  b,c,,";
        String separator = ",\\s*";
        return Arrays.equals(line.split(separator), new String[]{"a", "b", "c"})
                && Arrays.equals(line.split(separator, 2), new String[]{"a", "b,c,,"})
                && Arrays.equals(Pattern.compile(separator).split(line, -1),
                                 new String[]{"a", "b", "c", "", ""})
                && Arrays.equals("a:b:".split(":"), new String[]{"a", "b"})
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
