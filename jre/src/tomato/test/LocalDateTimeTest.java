package tomato.test;

import java.time.LocalDateTime;

public class LocalDateTimeTest {
    public static int test() {
        LocalDateTime time = LocalDateTime.of(2024, 1, 15, 12, 59, 59, 999999999);
        LocalDateTime next = time.plusNanos(1);
        return next.getDayOfMonth() == 15 && next.getHour() == 13 && next.getNano() == 0
                && time.isBefore(next) && next.minusNanos(1).equals(time)
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
