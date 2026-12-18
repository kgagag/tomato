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

    public static class Hidden {}
    public static class Lazy {
        public int instance;
        public static int value;
        public static void call() {}
    }
}
