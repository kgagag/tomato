// Exercise the optimizations with application classes and mutable data.
public final class OptimizationProbe {
    static class Base {
        int count;
        Base add(int delta) {
            if (delta < 0) delta = -delta;
            count += delta;
            return this;
        }
    }

    static class Middle extends Base { }
    static final class Counter extends Middle { long count = 41L; }

    static int bias = 3;
    static int[] table = {2, 5, 7, 11};

    static int accumulate(Base first, Base second, int n) {
        for (int i = 0; i < n; i++) {
            if (i == 5) first = second;
            first.add(table[i & 3] - bias).add(bias);
        }
        return first.count;
    }

    static int[] update(int[] values, int n) {
        if (values == null) return null;
        for (int i = 0; i < n; i++) values[i] += i + 1;
        return values;
    }

    static int twice(int[] values, int n) {
        int[] result = update(update(values, n), n);
        return result == null ? -1 : result[n - 1];
    }

    static void move(Object from, int i, Object to, int j, int n) {
        System.arraycopy(from, i, to, j, n);
    }

    static Class<?> type(Object x) { return x.getClass(); }

    static Base cast(Object x) { return (Base) x; }

    static void shortCopies() {
        char[] src = new char[70], dst = new char[70];
        for (int i = 0; i < src.length; i++) src[i] = (char)(0x8001 + i);
        for (int n : new int[]{0, 1, 2, 3, 16, 17, 63, 64, 65}) {
            for (int i = 0; i < 4; i++) {
                for (int j = 0; j < 4; j++) {
                    java.util.Arrays.fill(dst, '!');
                    move(src, i, dst, j, n);
                    for (int k = 0; k < dst.length; k++) {
                        char expected = k >= j && k < j + n ? src[i + k - j] : '!';
                        if (dst[k] != expected) throw new AssertionError("packed copy");
                    }
                }
            }
        }
        char[] saved = dst.clone();
        for (int bad : new int[]{-1, 7, Integer.MAX_VALUE}) {
            try { move(src, bad, dst, 0, 64); throw new AssertionError("bad source"); }
            catch (ArrayIndexOutOfBoundsException expected) {}
            try { move(src, 0, dst, bad, 64); throw new AssertionError("bad destination"); }
            catch (ArrayIndexOutOfBoundsException expected) {}
        }
        try { move(src, 0, dst, 0, -1); throw new AssertionError("negative length"); }
        catch (ArrayIndexOutOfBoundsException expected) {}
        try { move(new short[70], 0, dst, 0, 64); throw new AssertionError("different types"); }
        catch (ArrayStoreException expected) {}
        if (!java.util.Arrays.equals(dst, saved)) throw new AssertionError("write before exception");
    }

    static void blockCopies() {
        int[] src = new int[1056], dst = new int[1056];
        for (int i = 0; i < src.length; i++) src[i] = 0x12340000 + i;
        // Exercise all tails after a 4 KiB copy, including a range ending at the array boundary.
        for (int n = 1024; n < 1040; n++) {
            int from = src.length - n;
            int to = 1 + n % 4;
            java.util.Arrays.fill(dst, -1);
            move(src, from, dst, to, n);
            for (int i = 0; i < dst.length; i++) {
                int expected = i >= to && i < to + n ? src[from + i - to] : -1;
                if (dst[i] != expected) throw new AssertionError("block copy " + n + " at " + i);
            }
        }
    }

    static void arrays() {
        Object[] data = {new int[0], new Base[1], new int[1][2], new Counter()};
        Class<?>[] types = {int[].class, Base[].class, int[][].class, Counter.class};
        for (int i = 0; i < 400; i++) {
            if (type(data[i & 3]) != types[i & 3]) throw new AssertionError("wrong class");
            Base b = (i & 1) == 0 ? new Base() : new Counter();
            if (cast(b) != b || cast(null) != null) throw new AssertionError("wrong cast");
        }
        try { type(null); throw new AssertionError("null getClass"); }
        catch (NullPointerException expected) {}
        try { cast(data); throw new AssertionError("invalid cast"); }
        catch (ClassCastException expected) {}

        int[] ints = {1, 2, 3, 4, 5, 6};
        move(ints, 0, ints, 2, 4);
        move(ints, 2, ints, 1, 4);
        if (!java.util.Arrays.equals(ints, new int[]{1, 1, 2, 3, 4, 4}))
            throw new AssertionError("overlapping ints");
        char[] chars = "abcdefgh".toCharArray();
        move(chars, 0, chars, 2, 6);
        move(chars, 3, chars, 1, 3);
        if (!new String(chars).equals("abcdcdef"))
            throw new AssertionError("packed chars");
        long[] longs = {1L << 42, 2, 3};
        move(longs, 0, longs, 1, 2);
        if (longs[1] != 1L << 42 || longs[2] != 2) throw new AssertionError("long copy");
        Object[] refs = java.util.Arrays.copyOf(data, 6);
        move(refs, 0, refs, 1, 4);
        if (refs[1] != data[0] || refs[4] != data[3] || refs[5] != null)
            throw new AssertionError("reference copy");
        int[][] rows = {{1}, {2}, null};
        int[][] clone = rows.clone();
        move(rows, 1, clone, 0, 2);
        if (clone[0] != rows[1] || clone[1] != null || rows[0][0] != 1)
            throw new AssertionError("array of arrays");
    }

    static final class Entry {
        int key, value;
        Entry(int k) { key = k; value = 2 * k; }
    }

    static int scan(Entry[] entries, int key, boolean replace) {
        int total = 0;
        for (int i = 0; i < entries.length; ++i) {
            Entry e = entries[i];
            if (e.key != key) continue;
            if (replace) e = entries[++i];
            total += e.value;
        }
        return total;
    }

    static void checkReferences() {
        Entry[] entries = new Entry[129];
        for (int i = 0; i < entries.length; ++i) entries[i] = new Entry(i % 3);
        for (int n = 0; n < 64; n++) {
            entries[1].value = n;
            if (scan(entries, 1, false) != 84 + n) throw new AssertionError("stale field");
        }
        if (scan(entries, 1, true) != 172) throw new AssertionError("wrong receiver");
        entries[2] = null;
        try {
            scan(entries, 1, true);
            throw new AssertionError("missing null check");
        } catch (NullPointerException expected) { }
        try {
            scan(new Entry[]{new Entry(1)}, 1, true);
            throw new AssertionError("missing bounds check");
        } catch (ArrayIndexOutOfBoundsException expected) { }
    }

    static int compare(double x, double y) {
        int flags = 0;
        if (x == y) flags |= 1;
        if (x != y) flags |= 2;
        if (x < y) flags |= 4;
        if (x <= y) flags |= 8;
        if (x > y) flags |= 16;
        if (x >= y) flags |= 32;
        return flags;
    }

    static int compare(float x, float y) {
        int flags = 0;
        if (x == y) flags |= 1;
        if (x != y) flags |= 2;
        if (x < y) flags |= 4;
        if (x <= y) flags |= 8;
        if (x > y) flags |= 16;
        if (x >= y) flags |= 32;
        return flags;
    }

    static double weighted(double[] values, float weight) {
        double sum = 0;
        for (int i = 0; i < values.length; i++) sum += values[i] * weight - 0.25;
        return sum;
    }

    static int divide(int a, int b) { return a / b; }
    static long divide(long a, long b) { return a / b; }
    static int remainder(int a, int b) { return a % b; }
    static long remainder(long a, long b) { return a % b; }

    static void checkArithmetic() {
        double[] d = {0.0, -0.0, 1.25, -3.75, Double.POSITIVE_INFINITY,
                      Double.NEGATIVE_INFINITY, Double.NaN};
        int flags = 0;
        for (double a : d) {
            for (double b : d) {
                flags = flags * 31 + compare(a, b);
                flags = flags * 31 + compare((float)a, (float)b);
            }
        }
        System.out.println(flags);
        double[] values = new double[4099];
        for (int i = 0; i < values.length; i++) values[i] = i * 0.125 - 4;
        for (int i = 1; i <= 12; i++) {
            System.out.println(Double.doubleToLongBits(weighted(values, i * 0.5f)));
            int b = i % 2 == 0 ? -1 : i;
            System.out.println(divide(Integer.MIN_VALUE, b));
            System.out.println(divide(Long.MIN_VALUE, b));
            System.out.println(remainder(Integer.MIN_VALUE, b));
            System.out.println(remainder(Long.MIN_VALUE, b));
        }
        try { divide(1, 0); throw new AssertionError(); }
        catch (ArithmeticException expected) { }
        try { divide(1L, 0L); throw new AssertionError(); }
        catch (ArithmeticException expected) { }
        try { remainder(1, 0); throw new AssertionError(); }
        catch (ArithmeticException expected) { }
        try { remainder(1L, 0L); throw new AssertionError(); }
        catch (ArithmeticException expected) { }
    }

    static int affine(int x, int from, int until) {
        for (int i = from; i < until; i++) x = 11 - x * 17;
        return x;
    }

    static long descending(long x, int from, int until) {
        for (int i = from; i > until; i--) x = x * 1000000007L - 13;
        return x;
    }

    static int changingBound(int end) {
        int x = 3;
        for (int i = 0; i < end; i++) {
            x = x * 19 + 1;
            end -= 2;
        }
        return x;
    }

    static void checkLoops() {
        int x = 1234567;
        long y = Long.MAX_VALUE;
        for (int n : new int[]{0, 1, 2, 15, 16, 17, 255, 256, 257, 4095, 4096, 4097, 8193}) {
            x = affine(x, Integer.MAX_VALUE - n, Integer.MAX_VALUE);
            y = descending(y, Integer.MIN_VALUE + n, Integer.MIN_VALUE);
            System.out.println(x);
            System.out.println(y);
            System.out.println(changingBound(n));
        }
    }

    public static void main(String[] args) {
        checkArithmetic();
        checkReferences();
        checkLoops();
        Base a = new Counter();
        Counter b = new Counter();
        for (int i = 0; i < 8; i++) {
            System.out.println(accumulate(a, b, 12) + a.count + b.count);
            // Compiled code must reload both fields on its next invocation.
            bias = i + 1;
            table = new int[] {i, -i, 19, bias};
            System.out.println(twice(table, 4));
            move(table, 0, table, 1, 3);
            move(table, 1, table, 0, 3);
            System.out.println(table[1] + table[2] + table[3]);
        }
        System.out.println(twice(null, 2));
        try { twice(table, 5); }
        catch (ArrayIndexOutOfBoundsException expected) { System.out.println(table[3]); }
        try { accumulate(a, null, 7); }
        catch (NullPointerException expected) { System.out.println(a.count); }

        move(table, 4, table, 4, 0);
        try { move(table, 0, new float[4], 0, 0); }
        catch (ArrayStoreException expected) { System.out.println(101); }
        try { move(null, 0, table, 0, 1); }
        catch (NullPointerException expected) { System.out.println(102); }
        try { move(table, 0, table, Integer.MAX_VALUE, 2); }
        catch (ArrayIndexOutOfBoundsException expected) { System.out.println(table[0]); }
        try { move(table, -1, table, 0, 1); }
        catch (ArrayIndexOutOfBoundsException expected) { System.out.println(table[1]); }
        try { move(table, 0, table, 0, -1); }
        catch (ArrayIndexOutOfBoundsException expected) { System.out.println(table[2]); }
        byte[] large = new byte[70000];
        large[0] = 37;
        move(large, 0, large, 69999, 1);
        System.out.println(large[69999]);
        move(large, 0, large, 1, 69999);
        System.out.println(large[1]);
        Base[] dest = new Base[2];
        try { move(new Object[] {a, table}, 0, dest, 0, 2); }
        catch (ArrayStoreException expected) { System.out.println(dest[0] == a && dest[1] == null); }
        arrays();
        shortCopies();
        blockCopies();
    }
}
