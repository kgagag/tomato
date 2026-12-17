package tomato.test;

public class TraceOverrideTest {
    static class Quiet extends RuntimeException {
        Quiet() {
            super("quiet", null, false, false);
        }
    }

    public static int test() {
        Throwable quiet = new Quiet();
        quiet.fillInStackTrace();
        StackTraceElement custom = new StackTraceElement("pkg.Example", "run", "Example.java", 7);
        StackTraceElement[] frames = {custom};
        Throwable e = new Throwable();
        e.setStackTrace(frames);
        frames[0] = null;
        quiet.setStackTrace(new StackTraceElement[]{custom});
        return quiet.getStackTrace().length == 0 && e.getStackTrace()[0] == custom
                && "pkg.Example.run(Example.java:7)".equals(custom.toString())
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
