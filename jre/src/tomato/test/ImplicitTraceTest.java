package tomato.test;

public class ImplicitTraceTest {
    private static int divide(int n) {
        return 1 / n;
    }

    private static int middle() {
        return divide(0);
    }

    public static int test() {
        try {
            middle();
            return Result.FAILED;
        } catch (ArithmeticException e) {
            StackTraceElement[] trace = e.getStackTrace();
            return trace.length >= 3 && "divide".equals(trace[0].getMethodName())
                    && trace[0].getClassName().equals("tomato.test.ImplicitTraceTest")
                    && "ImplicitTraceTest.java".equals(trace[0].getFileName())
                    && trace[0].getLineNumber() == 5 && trace[1].getLineNumber() == 9
                    && "middle".equals(trace[1].getMethodName()) && "test".equals(trace[2].getMethodName())
                    ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
