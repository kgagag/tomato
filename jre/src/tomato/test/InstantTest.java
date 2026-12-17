package tomato.test;

import java.time.Instant;
import java.time.Duration;

public class InstantTest {
    public static int test() {
        Instant before = Instant.ofEpochMilli(-1);
        Instant after = before.plusMillis(1001);
        return before.getEpochSecond() == -1 && before.getNano() == 999000000
                && after.toEpochMilli() == 1000 && Duration.between(before, after).toMillis() == 1001
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
