package tomato.test;

import java.util.regex.Pattern;
import java.util.regex.PatternSyntaxException;

public class RegexSyntaxTest {
    public static int test() {
        try {
            Pattern.compile("[a-z");
            return Result.FAILED;
        } catch (PatternSyntaxException expected) {
            return expected.getPattern().equals("[a-z") && expected.getIndex() >= 0
                    ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
