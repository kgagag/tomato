package tomato.test;

import java.util.Arrays;
import java.util.Base64;

public class Base64Test {
    public static int test() {
        byte[] input = {0, 1, 2, -1};
        byte[] encoded = Base64.getEncoder().encode(input);
        return Arrays.equals(encoded, new byte[]{'A', 'A', 'E', 'C', '/', 'w', '=', '='})
                && Arrays.equals(Base64.getDecoder().decode(encoded), input)
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
