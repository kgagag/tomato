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

    public static void main(String[] args) {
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
    }
}
