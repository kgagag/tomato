// No library calls in the measured algorithms. All inputs come from the run seed.
strictfp final class Compute extends Input {
    private final boolean[] marked = new boolean[16384];
    private final int[] ordered = new int[4096];
    private final double[] a = new double[4096], b = new double[4096];
    private final double[] product = new double[32 * 32];

    Compute(int seed) {
        super(seed);
        for (int i = 0; i < data.length; i++) {
            ordered[i] = data[i];
            a[i] = data[i] / 2147483648.0;
            b[i] = next() / 2147483648.0;
        }
        Algorithms.quick(ordered, 0, ordered.length - 1);
    }

    int mixed() {
        int x = data[0];
        for (int i = 1; i < data.length; i++) x = x * 31 + data[i] * (i + 3);
        return x;
    }

    int gcd() {
        int sum = 0;
        for (int i = 1; i < data.length; i += 2) {
            int x = data[i - 1] & 65535, y = data[i] & 65535;
            while (y != 0) {
                int r = x % y;
                x = y;
                y = r;
            }
            sum += x;
        }
        return sum;
    }

    int sieve() {
        int end = 12000 + (data[0] & 4095);
        for (int i = 2; i < end; i++) marked[i] = false;
        for (int p = 2; p * p < end; p++) {
            if (marked[p]) continue;
            for (int i = p * p; i < end; i += p) marked[i] = true;
        }
        int sum = 0;
        for (int i = 2; i < end; i++) if (!marked[i]) sum += i;
        return sum;
    }

    int bits() {
        int sum = 0;
        for (int i = 0; i < data.length; i++) {
            int x = data[i];
            x -= (x >>> 1) & 0x55555555;
            x = (x & 0x33333333) + ((x >>> 2) & 0x33333333);
            sum += (((x + (x >>> 4)) & 0x0f0f0f0f) * 0x01010101) >>> 24;
        }
        return sum;
    }

    long dot() {
        double sum = 0;
        for (int i = 0; i < a.length; i++) sum += a[i] * b[i];
        return (long)(sum * 1e9);
    }

    long matrix() {
        for (int i = 0; i < 32; i++) {
            for (int j = 0; j < 32; j++) {
                double value = 0;
                for (int k = 0; k < 32; k++) value += a[i * 32 + k] * b[k * 32 + j];
                product[i * 32 + j] = value;
            }
        }
        long sum = 0;
        for (int i = 0; i < product.length; i++) sum += (long)(product[i] * 1e8);
        return sum;
    }

    long polynomial() {
        double sum = 0;
        for (int i = 0; i < a.length; i++) {
            double x = a[i];
            sum += (((x * 1.25 + 2.5) * x - 3.0) * x + 0.75) * x;
        }
        return (long)(sum * 1e9);
    }

    int mandelbrot() {
        int sum = 0;
        double shift = a[0] * 0.01;
        for (int y = 0; y < 32; y++) {
            for (int x = 0; x < 48; x++) {
                double cx = x / 16.0 - 2.0 + shift, cy = y / 16.0 - 1.0;
                double u = 0, v = 0;
                int n = 0;
                while (u * u + v * v <= 4 && n < 48) {
                    double next = u * u - v * v + cx;
                    v = 2 * u * v + cy;
                    u = next;
                    n++;
                }
                sum += n;
            }
        }
        return sum;
    }

    private static int positives(int[] values) {
        int sum = 0;
        for (int i = 0; i < values.length; i++) if (values[i] >= 0) sum += values[i];
        return sum;
    }

    int predictable() { return positives(ordered); }
    int unpredictable() { return positives(data); }

    int nestedBranch() {
        int result = 0;
        for (int i = 0; i < data.length; i++) {
            int x = data[i];
            if (x < 0) {
                if ((x & 3) == 1) result += x;
                else result ^= x;
            } else if (x > 1000000000) result -= x;
            else result += x >>> 2;
        }
        return result;
    }

    int dispatch() {
        int s = 0;
        for (int i = 0; i < data.length; i++) {
            int x = data[i];
            switch (x & 7) {
                case 0: s += x; break;
                case 1: s ^= x; break;
                case 2: s -= x; break;
                case 3: s += x >>> 3; break;
                case 4: s *= 3; break;
                case 5: s = (s << 1) | (s >>> 31); break;
                case 6: s += i; break;
                default: s ^= x * i;
            }
        }
        return s;
    }

    int single() {
        int sum = 0;
        for (int i = 0; i < data.length; i++) sum += data[i];
        return sum;
    }

    int nestedLoop() {
        int sum = 0;
        for (int i = 0; i < 64; i++)
            for (int j = 0; j < 64; j++) sum += data[i * 64 + j];
        return sum;
    }

    int accumulators() {
        int u = 0, v = 0, w = 0, x = 0;
        for (int i = 0; i < data.length; i += 4) {
            u += data[i];
            v += data[i + 1];
            w += data[i + 2];
            x += data[i + 3];
        }
        return u + v + w + x;
    }

    int stride() {
        int sum = 0, step = 2 + (data[0] & 7);
        for (int j = 0; j < step; j++)
            for (int i = j; i < data.length; i += step) sum += data[i];
        return sum;
    }
}
