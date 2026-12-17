package tomato.test;

import java.time.LocalDate;

public class LocalDateTest {
    public static int test() {
        LocalDate leap = LocalDate.of(2024, 2, 28).plusDays(1);
        return leap.getDayOfMonth() == 29 && leap.plusDays(1).toString().equals("2024-03-01")
                && LocalDate.ofEpochDay(-1).toString().equals("1969-12-31")
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
