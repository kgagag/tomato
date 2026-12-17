package tomato.test;

import java.util.Random;
import java.util.Arrays;

public class RandomTest {
    public static int test() {
        Random r = new Random(42);
        if (r.nextInt() != -1170105035 || r.nextInt(100) != 63
                || r.nextLong() != -5843495416241995736L || r.nextBoolean()
                || r.nextFloat() != 0.9420735f || r.nextDouble() != 0.27707849007413665) {
            return Result.FAILED;
        }
        byte[] data = new byte[7];
        r.nextBytes(data);
        if (!Arrays.equals(data, new byte[] {-66, 106, 97, -86, -102, 12, 97})
                || r.nextInt(16) != 14 || r.nextInt(1073741825) != 969067502) return Result.FAILED;
        try {
            r.nextInt(0);
            return Result.FAILED;
        } catch (IllegalArgumentException expected) {
            return Result.SUCCESS;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
