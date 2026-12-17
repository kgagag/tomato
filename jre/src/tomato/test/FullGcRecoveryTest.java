package tomato.test;

public class FullGcRecoveryTest {
    private static void fill(int size) {
        byte[][] keep = new byte[size / 1024 + 1][];
        for (int i = 0; i < keep.length; i++) keep[i] = new byte[1024];
        throw new AssertionError();
    }

    public static int test() {
        Runtime runtime = Runtime.getRuntime();
        long max = runtime.maxMemory();
        if (max <= 0 || runtime.freeMemory() > runtime.totalMemory()
                || runtime.totalMemory() > max) return Result.FAILED;
        // Limit the deliberate OOM to small heaps, including Tomato's default.
        if (max <= 4 * 1024 * 1024) {
            try {
                fill((int) max);
                return Result.FAILED;
            } catch (OutOfMemoryError expected) {
                byte[] retry = new byte[4096];
                if (retry[0] != 0) return Result.FAILED;
            }
        }
        return Result.SUCCESS;
    }

    public static void main(String[] args) {
        if (Result.report("FullGcRecoveryTest", test()) != Result.SUCCESS) throw new AssertionError();
    }
}
