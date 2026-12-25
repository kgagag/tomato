// A CPU-only observer reports the longest interval between two samples during GC.
// Includes OS scheduling, timer overhead and waits of this thread, not just GC pauses.
public class GcLatency {
    static final int[][] keep = new int[120000][];
    static volatile boolean ready, stop;

    static class Meter extends Thread {
        long elapsed, count, gap;

        public void run() {
            long start = System.nanoTime(), previous = start, max = 0, samples = 0;
            ready = true;
            while (!stop) {
                long now = System.nanoTime();
                if (now - previous > max) max = now - previous;
                previous = now;
                samples++;
            }
            long end = System.nanoTime();
            elapsed = end - start;
            count = samples;
            gap = Math.max(max, end - previous);
        }
    }

    public static void main(String[] args) throws Exception {
        for (int i = 0; i < keep.length; i++) keep[i] = new int[]{i};
        System.gc();
        Meter meter = new Meter();
        meter.start();
        while (!ready) Thread.yield();
        for (int i = 0; i < 20; i++) System.gc();
        stop = true;
        meter.join();
        for (int i = 0; i < keep.length; i++) {
            if (keep[i][0] != i) throw new AssertionError("lost array " + i);
        }
        System.out.println(meter.elapsed + " " + meter.count + " " + meter.gap);
    }
}
