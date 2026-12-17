package tomato.test;

import java.time.LocalTime;
import java.time.DateTimeException;

public class LocalTimeTest {
    public static int test() {
        LocalTime time = LocalTime.of(23, 59, 59).plusSeconds(1);
        if (!time.equals(LocalTime.MIDNIGHT) || time.minusMinutes(1).getHour() != 23) {
            return Result.FAILED;
        }
        try {
            LocalTime.of(24, 0);
            return Result.FAILED;
        } catch (DateTimeException expected) {
            return Result.SUCCESS;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
