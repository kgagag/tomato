package tomato.test;

public class RethrowTraceTest {
    static RuntimeException make() {
        return new IllegalArgumentException("bad");
    }

    static void rethrow(RuntimeException e) {
        try {
            throw e;
        } catch (RuntimeException same) {
            throw same;
        }
    }

    public static int test() {
        RuntimeException e = make();
        try {
            rethrow(e);
            return Result.FAILED;
        } catch (RuntimeException caught) {
            if (caught != e || !e.getStackTrace()[0].getMethodName().equals("make")) return Result.FAILED;
            StackTraceElement[] copy = e.getStackTrace();
            copy[0] = null;
            if (e.getStackTrace()[0] == null || e.fillInStackTrace() != e) return Result.FAILED;
            return e.getStackTrace()[0].getMethodName().equals("test") ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
