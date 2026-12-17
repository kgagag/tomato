package java.util;

// JDK 8 Random 的 48 位线性同余序列。单线程解释器直接保存种子，不依赖 Unsafe。
public class Random implements java.io.Serializable {
    private static final long serialVersionUID = 3905348978240129619L;
    private static final long MULTIPLIER = 0x5DEECE66DL;
    private static final long MASK = (1L << 48) - 1;
    private static long unique = 8682522807148012L;
    private long seed;
    private boolean cached;
    private double gaussian;

    public Random() {
        this((unique *= 181783497276652981L) ^ System.nanoTime());
    }

    public Random(long seed) {
        setSeed(seed);
    }

    public void setSeed(long seed) {
        this.seed = (seed ^ MULTIPLIER) & MASK;
        cached = false;
    }

    protected int next(int bits) {
        seed = (seed * MULTIPLIER + 11) & MASK;
        return (int) (seed >>> (48 - bits));
    }

    public int nextInt() { return next(32); }

    public int nextInt(int bound) {
        if (bound <= 0) throw new IllegalArgumentException("bound must be positive");
        if ((bound & (bound - 1)) == 0) return (int) ((long) next(31) * bound >>> 31);
        // 舍弃最后一个不完整区间，保证取模后每个余数等概率。
        int bits, value;
        do {
            bits = next(31);
            value = bits % bound;
        } while (bits - value + (bound - 1) < 0);
        return value;
    }

    public long nextLong() { return ((long) next(32) << 32) + next(32); }
    public boolean nextBoolean() { return next(1) != 0; }
    public float nextFloat() { return next(24) * 0x1.0p-24f; }
    public double nextDouble() { return (((long) next(26) << 27) + next(27)) * 0x1.0p-53; }

    public void nextBytes(byte[] bytes) {
        int bits = 0;
        for (int i = 0; i < bytes.length; i++) {
            if ((i & 3) == 0) bits = nextInt();
            bytes[i] = (byte) bits;
            bits >>>= 8;
        }
    }

    public double nextGaussian() {
        if (cached) {
            cached = false;
            return gaussian;
        }
        double x, y, radius;
        do {
            x = 2 * nextDouble() - 1;
            y = 2 * nextDouble() - 1;
            radius = x * x + y * y;
        } while (radius >= 1 || radius == 0);
        double scale = StrictMath.sqrt(-2 * StrictMath.log(radius) / radius);
        gaussian = y * scale;
        cached = true;
        return x * scale;
    }
}
