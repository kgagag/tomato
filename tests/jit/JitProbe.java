public final class JitProbe {
    static int step(int x) { return x * 31 + 7; }

    static int fold(int n) {
        int x = 1;
        for (int i = 0; i < n; i++) x = step(x);
        return x;
    }

    int nested(int n, int a, int b, int c, int d) {
        int x = a;
        for (int i = 0; i < n; i++) {
            for (int j = 0; j < 8; j++) {
                if ((j & 1) != 0) x += c;
                else x = x * b + d;
            }
        }
        return x;
    }

    static int dense(int x) {
        switch (x) {
            case -1: return 19;
            case 0: return 7;
            case 1: return x;
            default: return -x;
        }
    }

    static int sparse(int x) {
        switch (x) {
            case -10000: return 8;
            case 10000: return 9;
            default: return x < 0 ? 1 : 2;
        }
    }

    static int shifts(int x, int y) {
        return (byte) x + (char) x - (short) x ^ (x << y) ^ (x >> y) ^ (x >>> y);
    }

    static long wide(long x, long y, int n) {
        return (x / y) ^ (x % y) ^ (x << n) ^ (x >> n) ^ (x >>> n);
    }

    static int divide(int[] output, int x, int y) {
        output[0]++;
        return x / y + x % y;
    }

    static void copy(int[] a, int[] b, int n) {
        for (int i = 0; i < n; i++) {
            b[0]++;
            b[1] += a[i];
        }
    }

    static int bytes(byte[] a, short[] b, char[] c, boolean[] d) {
        a[0] = -125;
        b[0] = -20000;
        c[0] = 65535;
        d[0] = true;
        return d[0] ? a[0] + b[0] + c[0] : -1;
    }

    static double arrays(long[] a, float[] b, double[] c) {
        for (int i = 0; i < a.length; i++) {
            a[i] = i + 10000000000L;
            b[i] = i * 0.25f;
            c[i] = a[i] + b[i] * 2.0;
        }
        return c[c.length - 1];
    }

    static float floating(float f, double d) {
        return (float)(-f * 3.0 + d / 2.0);
    }

    static long casts(double d, float f) {
        return ((long)d ^ (int)f) + (d < f ? 10 : 0) + (d >= f ? 20 : 0);
    }

    static Object choose(Object a, Object b) {
        return a == b ? null : a == null ? b : a;
    }

    static synchronized int locked(int x) { return x + 1; }
    static int caught(int x) {
        try { return 5 / x; } catch (ArithmeticException e) { return 99; }
    }

    // Called only once. Calls on either side of the loop keep the whole method interpreted.
    static void once(int n) {
        int x = locked(0);
        do { x = step(x); } while (--n > 0);
        System.out.println(x);
    }

    static final class Worker extends Thread {
        int result;
        public void run() { result = fold(1000000); }
    }

    public static void main(String[] args) throws Exception {
        JitProbe self = new JitProbe();
        int[] output = new int[2];
        for (int i = -2; i <= 2; i++) {
            System.out.println(step(i));
            System.out.println(fold(50000 + i));
            System.out.println(self.nested(12000 + i, -3, 5, i, 47));
            System.out.println(dense(i) + sparse(i * 10000));
            System.out.println(shifts(-1234567, i * 65));
            System.out.println(wide(Long.MIN_VALUE, i == 0 ? -1 : i, i * 67));
            System.out.println(bytes(new byte[1], new short[1], new char[1], new boolean[1]));
            System.out.println(arrays(new long[23], new float[23], new double[23]));
            System.out.println(floating(3.25f, i));
            System.out.println(casts(Double.NaN, Float.POSITIVE_INFINITY));
            System.out.println(casts(Double.NEGATIVE_INFINITY, -5.5f));
            System.out.println(choose(i == 0 ? null : self, output) == self);
            System.out.println(choose(self, self) == null);
            System.out.println(locked(i) + caught(i));
            try { System.out.println(divide(output, Integer.MIN_VALUE, i)); }
            catch (ArithmeticException e) { System.out.println("zero " + output[0]); }
            try { copy(i == 0 ? null : new int[]{2, 7}, output, 3); }
            catch (ArrayIndexOutOfBoundsException e) { System.out.println("bounds " + output[0]); }
            catch (NullPointerException e) { System.out.println("null " + output[0]); }
            System.out.println(output[1]);
        }
        HeapProbe.Child survivor = new HeapProbe.Child();
        HeapProbe.run(survivor);
        GenericProbe.run();
        LibraryProbe.run();
        once(200000);
        Worker w = new Worker();
        w.start();
        for (int i = 0; i < 2000; i++) {
            int[] a = new int[1024];
            a[0] = i;
        }
        w.join();
        System.out.println(w.result);
        HeapProbe.run(survivor);
        // Reuse compiled entries with fresh receivers after GC.
        GenericProbe.run();
        LibraryProbe.run();
    }
}
