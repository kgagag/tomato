// Two cache slots. No library calls between the first and last probe.
public final class CacheProbe {
    static int prime(int x) { return x; }
    static int hot(int x) { return x + 1; }
    static int cold(int x) { return x * 3; }
    static int late(int x) { return x - 7; }

    // The synchronized call keeps the two loop entries independent of whole-method compilation.
    static synchronized int seed(int n) { return n; }

    static int loop(int n) {
        int sum = seed(n);
        for (int i = 0; i < n; i++) sum += i;
        return sum;
    }

    public static void main(String[] args) {
        // Clear any second chances left over from VM startup.
        int n = prime(prime(2));
        n = hot(hot(hot(n)));
        // hot was reused, cold was only executed once. LRU would evict hot.
        n = cold(cold(n));
        n = late(late(n));
        // Two calls recompile hot when a single slot forced it out.
        // With two slots the existing entry must still be present.
        n = hot(hot(n));
        n = cold(cold(n));
        System.out.println(n);
        System.out.println(loop(1000));
        n = hot(hot(n));
        n = late(late(n));
        System.out.println(loop(2000) + n);
    }
}
