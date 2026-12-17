package tomato.test;

import java.util.IllegalFormatConversionException;
import java.util.MissingFormatArgumentException;

public class FormatExceptionTest {
    public static int test() {
        try {
            String.format("%d", "8");
            return Result.FAILED;
        } catch (IllegalFormatConversionException expected) {
            if (expected.getConversion() != 'd') return Result.FAILED;
        }
        try {
            String.format("%s %s", "missing");
            return Result.FAILED;
        } catch (MissingFormatArgumentException expected) {
            return Result.SUCCESS;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
