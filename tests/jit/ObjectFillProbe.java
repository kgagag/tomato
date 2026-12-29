// Escape into real arrays, then check the objects again after GC.
public final class ObjectFillProbe {
    static class Point {
        final int x, y;
        int zero;
        Point(int x, int y) { this.y = y; this.x = x; }
    }
    static final class Sub extends Point {
        Sub(int x) { super(x, x); }
    }
    static final class Token {
        final int n;
        Token(int n) { this.n = n; }
    }
    static final class Holder {
        final Token[] values;
        Holder(Token[] values) { this.values = values; }
    }
    static int readBack(Token[] values) {
        Holder holder = new Holder(values);
        int sum = 0;
        for (int i = 0; i < 32; i++) sum += holder.values.length;
        return sum;
    }
    static Point[] points;
    static void fill(int start, int seed) {
        for (int i = start; i < points.length; i++)
            points[i] = new Point(i ^ seed, 3 * i + seed);
    }
    static void tokens(Token[] dest, int seed, int limit) {
        for (int i = 0; i < limit; i++) dest[i] = new Token(seed - i);
    }
    static int calls;
    static final class Checked {
        Checked(int i) {
            calls++;
            if (i == 11) throw new IllegalArgumentException();
        }
    }
    static void checked(Checked[] dest) {
        for (int i = 0; i < dest.length; i++) dest[i] = new Checked(i);
    }
    static int test(int n, int seed) {
        points = new Point[n];
        int start = seed & 3;
        fill(start, seed);
        Token[] dest = new Token[n];
        tokens(dest, seed, n);
        if (n > 4096) System.gc();
        int sum = 0;
        for (int i = 0; i < n; i++) {
            Point p = points[i];
            if (i < start) {
                if (p != null) throw new AssertionError();
            } else {
                if (p.x != (i ^ seed) || p.y != 3 * i + seed || p.zero != 0)
                    throw new AssertionError();
                p.zero = i + 1;
                sum += p.x;
            }
            if (dest[i].n != seed - i || (i > 0 && dest[i] == dest[i - 1]))
                throw new AssertionError();
            sum += dest[i].n;
        }
        return sum;
    }
    public static void main(String[] args) {
        int sum = 0;
        Token[] sample = new Token[9];
        for (int i = 0; i < 2048; i++)
            if (readBack(sample) != sample.length * 32) throw new AssertionError();
        for (int i = 0; i < 128; i++) {
            sum += test(513 + i, Integer.MAX_VALUE - i);
            Checked[] dest = new Checked[20];
            try { checked(dest); throw new AssertionError(); }
            catch (IllegalArgumentException expected) {
                if (dest[10] == null || dest[11] != null || calls != (i + 1) * 12)
                    throw new AssertionError();
            }
        }
        for (int n : new int[] {0, 1, 7, 8, 9, 63, 64, 65, 4095, 4096, 4097, 8195})
            sum += test(n, 0);
        Token[] shortArray = new Token[17];
        tokens(shortArray, 0, -1);
        if (shortArray[0] != null) throw new AssertionError();
        tokens(shortArray, 0, 9);
        if (shortArray[8].n != -8 || shortArray[9] != null) throw new AssertionError();
        try { tokens(shortArray, 7, 18); throw new AssertionError(); }
        catch (ArrayIndexOutOfBoundsException expected) {
            if (shortArray[16].n != -9) throw new AssertionError();
        }
        points = new Sub[20];
        try { fill(0, 0); throw new AssertionError(); }
        catch (ArrayStoreException expected) {
            if (points[0] != null) throw new AssertionError();
        }
        points = new Point[20];
        try { fill(-1, 0); throw new AssertionError(); }
        catch (ArrayIndexOutOfBoundsException expected) {
            if (points[0] != null) throw new AssertionError();
        }
        points = null;
        try { fill(0, 0); throw new AssertionError(); }
        catch (NullPointerException expected) {}
        System.out.println(sum);
    }
}
