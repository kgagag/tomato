// A local pair may disappear. The published and recoverable pairs must remain real objects.
public final class VirtualProbe {
    static final class Pair {
        final int x;
        final long y;
        Pair(int x, long y) { this.x = x; this.y = y; }
    }

    static Pair published;

    static long local(int x, long y) {
        Pair p = new Pair(x, y);
        return p.x * 13L + p.y;
    }

    static long escape(int x, long y) {
        Pair p = new Pair(x, y);
        if (x == 800) published = p;
        return p.x + p.y;
    }

    static long recover(int x, long y, int divisor) {
        Pair p = new Pair(x, y);
        try { return p.x + p.y / divisor; }
        catch (ArithmeticException ex) { return p.y - p.x; }
    }

    static final class Cell {
        int value;
        volatile int ready;
        byte flag;
    }

    static int overwritten(int x) {
        Cell c = new Cell();
        c.value = x;
        c.value += 17;
        return c.value;
    }

    static int ordered(int x) {
        Cell c = new Cell();
        c.ready = x;
        return c.ready;
    }

    static int narrow(int x) {
        Cell c = new Cell();
        c.flag = (byte) x;
        return c.flag;
    }

    static int writes;
    static int late(int x) { return x ^ 101; }
    static int later(int x) { return x ^ 202; }

    // Resolve two branches separately, each after the previous version was installed.
    static int choose(int x) {
        writes++;
        if (x < 800) return x;
        return x < 1400 ? late(x) : later(x);
    }

    public static synchronized void main(String[] args) {
        long sum = 0;
        for (int i = 0; i < 2000; i++) {
            sum += local(i, -5000000000L + i);
            sum += escape(i, 5000000000L + i);
            sum += recover(i, 4900000000L + i, i == 1333 ? 0 : 7);
            sum += overwritten(i) + ordered(i) + narrow(i);
            sum += choose(i);
        }
        if (writes != 2000) throw new AssertionError("replayed write");
        System.out.println(sum + published.x + published.y);
    }
}
