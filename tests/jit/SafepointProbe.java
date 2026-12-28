// Hold the only reference to a mutable array in a compiled loop while another
// thread alternates between GC and stack dumps. No timing assumptions.
public final class SafepointProbe extends Thread {
    static final class Gate {
        volatile int progress;
        volatile boolean running;
        int[] input;
    }

    final Gate gate = new Gate();
    final String mode;
    boolean passed;

    SafepointProbe(String mode) {
        this.mode = mode;
    }

    static int spin(Gate g) {
        int[] data = g.input;
        g.input = null;
        int n = 0;
        long sum = 0;
        double d = 0;
        do {
            n++;
            data[0]++;
            sum += 17;
            d += 0.5;
            g.progress = n;
        } while (g.running);
        return data[0] == n && sum == n * 17L && d == n * 0.5 && data[1] == 73 ? n : -1;
    }

    static int outer(Gate g) {
        int n = spin(g);
        return n + 1;
    }

    // Called just once. The unconditional backedge can resume at the OSR entry.
    static boolean once(Gate g) {
        int[] data = g.input;
        g.input = null;
        int n = 0;
        while (g.running) {
            data[0]++;
            g.progress = ++n;
        }
        return data[0] == n && data[1] == 73;
    }

    // Both arrays live only in this frame. Resumption must skip the destructive
    // setup, reload their addresses and preserve the running total and index.
    static boolean arrays(Gate g) {
        int[] data = g.input;
        g.input = null;
        int[] counts = new int[2];
        int n = 0;
        long sum = 0;
        while (n < 512 || g.running) {
            int i = n & 1;
            sum += data[i];
            counts[i] = counts[i] + 1;
            g.progress = ++n;
        }
        return sum == (n / 2) * 73L && counts[0] == n - n / 2 && counts[1] == n / 2;
    }

    public void run() {
        gate.input = new int[] {0, 73};
        if (mode.equals("osr")) {
            passed = once(gate);
            return;
        }
        boolean nested = mode.equals("nested");
        Gate warm = new Gate();
        if (mode.equals("arrays")) {
            for (int i = 0; i < 30; ++i) {
                warm.input = new int[] {0, 73};
                if (!arrays(warm)) throw new AssertionError("array warmup");
            }
            passed = arrays(gate);
            return;
        }
        for (int i = 0; i < 30; ++i) {
            warm.input = new int[] {0, 73};
            if ((nested ? outer(warm) : spin(warm)) != (nested ? 2 : 1)) return;
        }
        passed = (nested ? outer(gate) : spin(gate)) > 1;
    }

    void exercise() throws InterruptedException {
        gate.running = true;
        start();
        try {
            for (int i = 0; i < 8; ++i) {
                // Allow the asynchronous compiler to install the hot loop.
                int previous = gate.progress;
                while (gate.progress - previous < 250000) {
                    if (!isAlive()) throw new AssertionError("worker stopped");
                    Thread.yield();
                }
                System.gc();
                boolean found = false;
                String method = mode.equals("osr") ? "once" : mode.equals("arrays") ? "arrays" : "spin";
                for (StackTraceElement element : getStackTrace())
                    if (element.getMethodName().equals(method)) found = true;
                if (!found) throw new AssertionError("missing compiled frame");
            }
        } finally {
            gate.running = false;
            join();
        }
        if (!passed) throw new AssertionError("loop state changed");
    }

    static int sum(int n) {
        int total = 0;
        for (int i = 0; i < n; ++i) total += i;
        return total;
    }

    public static void main(String[] args) throws Exception {
        if (args.length == 0) {
            for (int i = 0; i < 5; ++i) System.out.println(sum(1000000 + i));
        } else {
            new SafepointProbe(args[0]).exercise();
            System.out.println("tomato/test/SafepointProbe passed");
        }
    }
}
