package tomato.test;

import java.io.ByteArrayOutputStream;
import java.io.PrintStream;

public class PrintTraceTest {
    public static int test() {
        Throwable cause = new IllegalArgumentException("inner");
        RuntimeException error = new RuntimeException("outer", cause);
        error.addSuppressed(new IllegalStateException("extra"));
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        error.printStackTrace(new PrintStream(bytes));
        String text = bytes.toString();
        return text.startsWith("java.lang.RuntimeException: outer")
                && text.contains("at tomato.test.PrintTraceTest.test(PrintTraceTest.java:")
                && text.contains("Suppressed: java.lang.IllegalStateException: extra")
                && text.contains("Caused by: java.lang.IllegalArgumentException: inner")
                && text.contains(" more") ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
