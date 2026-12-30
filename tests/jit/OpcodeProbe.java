public class OpcodeProbe {
    long value = 1L << 34;

    // Post-increments need dup_x2, dup2_x1 and dup2_x2 respectively.
    static long increment(int[] ints, OpcodeProbe box, long[] longs, int i) {
        return ints[i]++ * 7L + box.value++ * 3 + longs[i]++;
    }

    static long divide(int x, long y) {
        return x / -8 + (x % 8) * 19L + (y / 256) * 13 + y % -256
                + x / Integer.MIN_VALUE + y % Long.MIN_VALUE + y / -1;
    }

    static float single(float a, float b) { return a % b; }
    static double twice(double a, double b) { return a % b; }
    static int[][] matrix(int m, int n) { return new int[m][n]; }
    static Object[][][] partial(int m, int n) { return new Object[m][n][]; }

    static long dense(int x, long live) {
        switch (x) {
            case -4: return live + 1;
            case -3: return live + 2;
            case -2: case 0: return live + 3;
            case 1: return live + 4;
            case 2: return live + 5;
            case 3: return live + 6;
            default: return live - 1;
        }
    }

    static long sparse(int x, long live) {
        switch (x) {
            case Integer.MIN_VALUE: return live + 7;
            case -10000: return live + 6;
            case -500: return live + 5;
            case -3: return live + 4;
            case 1: return live + 3;
            case 90: return live + 2;
            case 1000000: return live + 1;
            case Integer.MAX_VALUE: return live;
            default: return -live;
        }
    }

    interface Op { int apply(int x); }
    static class Add implements Op { public int apply(int x) { return x + 11; } }
    static class Sub implements Op { public int apply(int x) { return x - 11; } }
    static class Mul implements Op { public int apply(int x) { return x * 7; } }
    static int dispatch(Op op, int x) { return op.apply(x); }

    public static synchronized void main(String[] args) {
        int[] keys = {Integer.MIN_VALUE, -10000, -500, -5, -4, -3, -2, -1, 0, 1, 2, 3,
                      4, 90, 1000000, Integer.MAX_VALUE};
        double[] fp = {-0.0, 3.5, -9.25, 0.0, Double.POSITIVE_INFINITY, Double.NaN, 1e20};
        int[] ints = {Integer.MAX_VALUE, -3};
        long[] longs = {Long.MAX_VALUE, 11};
        OpcodeProbe box = new OpcodeProbe();
        Op[] ops = {new Add(), new Sub(), new Mul()};
        long sum = 0;
        for (int i = 0; i < 1024; i++) {
            int x = keys[i % keys.length];
            long y = (long) x << 32;
            sum = sum * 31 + divide(x, y) + divide(-i, i - 512L);
            sum += dispatch(ops[i == 1001 ? 2 : i & 1], i);
            sum += increment(ints, box, longs, i & 1);
            sum = dense(x, sum) + sparse(x, i);
            double a = fp[i % fp.length], b = fp[(i / fp.length) % fp.length];
            sum += Float.floatToIntBits(single((float) a, (float) b));
            sum += Double.doubleToLongBits(twice(a, b));
            int[][] m = matrix(2, i % 5);
            Object[][][] p = partial(1, 2);
            if (m[0] == m[1] || p[0][1] != null) throw new AssertionError();
            sum += m[1].length + p[0].length;
        }
        System.out.println(sum);
        System.out.println(matrix(0, 3).length);
        try {
            matrix(0, -1);
            throw new AssertionError();
        } catch (NegativeArraySizeException expected) {
            System.out.println("negative inner dimension");
        }
    }
}
