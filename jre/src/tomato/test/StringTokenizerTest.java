package tomato.test;

import java.util.StringTokenizer;

public class StringTokenizerTest {
    public static int test() {
        StringTokenizer tokens = new StringTokenizer(",a,,b,c,", ",");
        return tokens.countTokens() == 3 && tokens.nextToken().equals("a")
                && tokens.nextToken().equals("b") && tokens.nextToken().equals("c")
                && !tokens.hasMoreTokens() ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
