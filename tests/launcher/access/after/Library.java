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

    public interface Base {
        default int value() { return 1; }
    }
    public interface Refined extends Base { int value(); }
    public interface Other {
        default int value() { return 2; }
    }

    public static class FieldParent {
        public int value = 7, ordinary = 8;
    }
    public interface Fields {
        int value = ++Library.initialized;
        int only = 9;
        long ordinary = 10L;
    }
    public interface Derived extends Fields {
        default int stillHere() { return 1; }
    }
    public static class FieldChild extends FieldParent implements Derived {}

    static abstract class Hidden {}
    public static abstract class AbstractTarget {
        static { initialized++; }
    }
    public interface InterfaceTarget {
        int MARKER = ++Library.initialized;
    }
    public static class Lazy {
        public int instance;
        static { initialized++; }
        private static int value;
        private static void call() {}
    }
}
