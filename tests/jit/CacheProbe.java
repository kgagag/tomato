// Two cache slots. No library calls between the first and last probe.
public final class CacheProbe {
    static int hot(int x) { return x + 1; }
    static int cold(int x) { return x * 3; }
    static int late(int x) { return x - 7; }

    static int loop(int n) {
        // Allocation prevents whole-method compilation. Both calls need an OSR entry.
        int[] seed = {n};
        int sum = seed[0];
        for (int i = 0; i < n; i++) sum += i;
        return sum;
    }

    public static void main(String[] args) {
        int n = hot(hot(2));
        n = cold(cold(n));
        // Touch hot again so that cold is evicted even though hot arrived first.
        n = hot(n);
        n = late(late(n));
        n = hot(n);
        n = cold(cold(n));
        System.out.println(n);
        System.out.println(loop(1000));
        n = hot(hot(n));
        n = late(late(n));
        System.out.println(loop(2000) + n);
    }
}
