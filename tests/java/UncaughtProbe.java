package tomato.test;

public class UncaughtProbe {
    private static void fail() {
        throw new IllegalArgumentException("bad value");
    }

    public static void main(String[] args) {
        try {
            fail();
        } catch (IllegalArgumentException cause) {
            RuntimeException outer = new RuntimeException("outer", cause);
            outer.addSuppressed(new IllegalStateException("suppressed"));
            throw outer;
        }
    }
}
