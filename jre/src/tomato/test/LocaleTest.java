package tomato.test;

import java.util.Locale;

public class LocaleTest {
    public static int test() {
        Locale locale = new Locale("EN", "us");
        return locale.equals(Locale.US) && "i".toUpperCase(Locale.US).equals("I")
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
