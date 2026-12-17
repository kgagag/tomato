package tomato.test;

import java.util.StringJoiner;

public class StringJoinerTest {
    public static int test() {
        StringJoiner joiner = new StringJoiner(", ", "[", "]");
        joiner.setEmptyValue("empty");
        if (!joiner.toString().equals("empty")) return Result.FAILED;
        joiner.add("A").add("中").add("B");
        return joiner.toString().equals("[A, 中, B]") && joiner.length() == 9
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
