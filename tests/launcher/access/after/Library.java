package api;

public class Library {
    private int secret;
    int local;
    protected int guarded;
    public final int fixed;
    private static int global;
    public static final int limit;
    public static int initialized;

    public Library() { fixed = 7; }
    static { limit = 8; }

    private int read() { return 1; }
    int compute() { return 2; }
    protected int count() { return 3; }
    private static int run() { return 5; }

    static class Hidden {}
    public static class Lazy {
        public int instance;
        static { initialized++; }
        private static int value;
        private static void call() {}
    }
}
