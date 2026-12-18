package tomato.test;

import java.util.regex.Matcher;
import java.util.regex.Pattern;

public class RegexMatrixTest {
    // 本组结束后即可回收输入数组。
    private final String[] inputs = {
        "", "a", "A", "aa", "a1", "01", "-3", "3.5", "_x", "中", "🍅", "１２", " ", "a\nb"
    };

    private static int check(String id, int i, boolean actual, boolean expected, boolean trace) {
        if (trace || actual != expected) {
            StringHelper.print20240503("@@regex/" + id + "/" + i + "=" + actual);
        }
        int result = actual == expected ? Result.SUCCESS : Result.FAILED;
        return Result.report("RegexMatrixTest", result);
    }

    // 逐个列出应该完整匹配的输入，同一个 Matcher 在不同输入之间反复 reset。
    private void row(boolean trace, String id, String regex, String... accepted) {
        Matcher matcher = Pattern.compile(regex).matcher("");
        for (int i = 0; i < inputs.length; i++) {
            boolean expected = false;
            for (String word : accepted) {
                if (word.equals(inputs[i])) expected = true;
            }
            boolean actual = matcher.reset(inputs[i]).matches();
            if (check(id, i, actual, expected, trace) != Result.SUCCESS) throw new AssertionError(id);
        }
    }

    private void run(boolean trace) {
        row(trace, "asciiDigits", "\\d+", "01");
        row(trace, "unicodeDigits", "(?U)\\d+", "01", "１２");
        row(trace, "number", "[+-]?\\d+(?:\\.\\d+)?", "01", "-3", "3.5");
        row(trace, "identifier", "[a-zA-Z_]\\w*", "a", "A", "aa", "a1", "_x");
        row(trace, "unicodeLetters", "\\p{L}+", "a", "A", "aa", "中");
        row(trace, "foldCase", "(?i)a+", "a", "A", "aa");
        row(trace, "repeat", "(.)\\1", "aa");
        row(trace, "optional", "a?", "", "a");
        row(trace, "space", "\\s+", " ");
        row(trace, "line", "a.*", "a", "aa", "a1");
        row(trace, "dotAll", "(?s)a.*", "a", "aa", "a1", "a\nb");
        row(trace, "codePoint", ".", "a", "A", "中", "🍅", " ");
        row(trace, "nonAscii", "[^\\x00-\\x7f]+", "中", "🍅", "１２");
        row(trace, "lookahead", "(?=.*\\d)\\w+", "a1", "01");
    }

    public static void test() {
        new RegexMatrixTest().run(false);
    }

    public static void main(String[] args) {
        new RegexMatrixTest().run(true);
    }
}
