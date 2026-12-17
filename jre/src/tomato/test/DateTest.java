package tomato.test;

import java.util.Date;

public class DateTest {
    public static int test() {
        Date date = new Date(-1L);
        Date copy = (Date) date.clone();
        copy.setTime(0);
        return date.getTime() == -1L && date.before(copy) && copy.after(date)
                && date.compareTo(new Date(-1)) == 0 && !copy.equals(date)
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
