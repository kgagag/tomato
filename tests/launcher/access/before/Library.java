package api;

// Compile the client against this version, then replace only the library.
public class Library {
    public int secret, local, guarded, fixed;
    public static int global, limit, initialized;

    public int read() { return 1; }
    public int compute() { return 2; }
    public int count() { return 3; }
    public int removed() { return 4; }
    public static int run() { return 5; }

    public interface Base {
        default int value() { return 1; }
    }
    public interface Refined extends Base {}
    public interface Other {}

    public static class FieldParent {
        public int value = 7, ordinary = 8;
    }
    public static class FieldChild extends FieldParent {
        public int value = 12, only, ordinary;
        public int stillHere() { return 1; }
    }

    public static class Hidden {}
    public static class Missing {}
    public static class AbstractTarget {}
    public static class InterfaceTarget {}
    public static class Lazy {
        public int instance;
        public static int value;
        public static void call() {}
    }
}
