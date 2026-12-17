package tomato.test;

public class StringInternTest {
    private static String fromChars() {
        return new String(new char[]{'t', 'm', 't', '-', '9', '4', '7', '2'});
    }

    public static int testLiteral() {
        String literal = "Tomato-中-😀";
        String copy = new String(literal);
        return copy != literal && copy.intern() == literal && literal.intern() == literal
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testFirstInstance() {
        String a = fromChars();
        String b = fromChars();
        String first = a.intern();
        return a != b && first == a && b.intern() == first
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testUtf16Keys() {
        String high = new String(new char[]{0xd800});
        String low = new String(new char[]{0xdc00});
        String other = new String(new char[]{0xd800});
        return high.intern() == other.intern() && high.intern() != low.intern()
                && high.intern() != "\ufffd".intern() ? Result.SUCCESS : Result.FAILED;
    }

    public static int testExceptionMessage() {
        String literal = "/ by zero";
        try {
            int n = 0;
            int ignored = 3 / n;
        } catch (ArithmeticException expected) {
            return literal == "/ by zero".intern() && expected.getMessage().intern() == literal
                    ? Result.SUCCESS : Result.FAILED;
        }
        return Result.FAILED;
    }

    public static void main(String[] args) {
        if (testLiteral() != Result.SUCCESS) throw new AssertionError("testLiteral");
        if (testFirstInstance() != Result.SUCCESS) throw new AssertionError("testFirstInstance");
        if (testUtf16Keys() != Result.SUCCESS) throw new AssertionError("testUtf16Keys");
        if (testExceptionMessage() != Result.SUCCESS) throw new AssertionError("testExceptionMessage");
    }
}
