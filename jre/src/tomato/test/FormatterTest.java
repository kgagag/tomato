package tomato.test;

import java.util.Formatter;
import java.util.Locale;

public class FormatterTest {
    public static int test() {
        Formatter f = new Formatter(Locale.US);
        f.format("%2$s %1$+.2f (%1$.1e)", 12.345, "cost");
        return f.toString().equals("cost +12.35 (1.2e+01)") ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
