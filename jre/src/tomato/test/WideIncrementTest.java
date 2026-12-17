package tomato.test;

public class WideIncrementTest {
    public static int testSignedDelta() {
        int value = 19;
        value += 32767;
        if (value != 32786) return Result.FAILED;
        value -= 32768;
        return value == 18 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testOverflow() {
        int value = Integer.MAX_VALUE;
        value += 128;
        return value == Integer.MIN_VALUE + 127 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (testSignedDelta() != Result.SUCCESS || testOverflow() != Result.SUCCESS) {
            throw new AssertionError();
        }
    }
}
