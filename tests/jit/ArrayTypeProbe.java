public final class ArrayTypeProbe {
    static int initialized;
    interface Marker {}
    static class Parent {}
    static final class Late extends Parent implements Marker {
        static { initialized++; }
    }
    static final class Other {}

    static void check(boolean ok) {
        if (!ok) throw new AssertionError();
    }

    static Object[] identity(Object[] values) { return values; }
    static Object[] cast(Object value) { return identity((Object[]) value); }

    static Object replace(Object[] values, int index, Object value) {
        Object[] array = identity(values);
        Object old = array[index];
        array[index] = value;
        return old;
    }

    static void reject(Object[] array, Object value) {
        Object old = array[0];
        try {
            replace(array, 0, value);
            throw new AssertionError("missing array store check");
        } catch (ArrayStoreException expected) {
            check(array[0] == old);
        }
    }

    static Class<?> component(Class<?> type) { return type.getComponentType(); }
    static Object allocate(Class<?> type, int len) {
        return java.lang.reflect.Array.newInstance(type, len);
    }

    static void putInts(Object[] dst, int n) { dst[0] = new int[n]; }
    static void putParents(Object[] dst, int n) { dst[0] = new Parent[n]; }
    static void putRows(Object[] dst, int n) { dst[0] = new int[n][]; }

    static final class Buffers {
        final boolean[] flags;
        final byte[] data;
        final float[] floats;
        final long[] wide;
        final double[] doubles;
        final short[] shorts;
        final char[] chars;
        Buffers(int n) {
            flags = new boolean[n];
            data = new byte[n];
            floats = new float[n];
            wide = new long[n];
            doubles = new double[n];
            shorts = new short[n];
            chars = new char[n];
        }
        int fill(int count) {
            int sum = 0;
            for (int i = 0; i < count; i++) {
                flags[i] = (i & 1) == 0;
                data[i] = (byte)(i + 126);
                floats[i] = i + .5f;
                wide[i] = (1L << 40) + i;
                doubles[i] = wide[i] + floats[i];
                shorts[i] = (short)(32767 + i);
                chars[i] = (char)(65535 - i);
                sum += (flags[i] ? data[i] : shorts[i]) + chars[i] + (int)(doubles[i] - wide[i]);
            }
            return sum;
        }
    }

    static void heapPaths() {
        int[][] ints = new int[1][];
        int[][][] rows = new int[1][][];
        Parent[][] types = new Parent[1][];
        int hash = 1;
        for (int i = 0; i < 1500; i++) {
            int n = (i * 7) & 63;
            putInts(ints, n);
            putParents(types, n);
            putRows(rows, n);
            check(ints[0].length == n && types[0].length == n && rows[0].length == n);
            if (n != 0) {
                check(ints[0][n-1] == 0 && types[0][n-1] == null && rows[0][n-1] == null);
                ints[0][n-1] = 77;
                types[0][n-1] = new Parent();
                rows[0][n-1] = ints[0];
            }
            hash = hash * 31 + new Buffers(n).fill(n);
            if (i == 800) System.gc();
        }
        System.out.println(hash);
        putParents(new Object[1][], 4);
        try { putParents(new Late[1][], 4); throw new AssertionError(); }
        catch (ArrayStoreException expected) {}
        try { putInts(new long[1][], 4); throw new AssertionError(); }
        catch (ArrayStoreException expected) {}
        try { putRows(ints, 4); throw new AssertionError(); }
        catch (ArrayStoreException expected) {}
        try { putInts(null, -1); throw new AssertionError(); }
        catch (NegativeArraySizeException expected) {}
        try { putInts(new int[0][], -1); throw new AssertionError(); }
        catch (NegativeArraySizeException expected) {}
        Buffers b = new Buffers(9);
        try { b.fill(10); throw new AssertionError(); }
        catch (ArrayIndexOutOfBoundsException expected) {}
        check(b.chars[8] == 65527 && b.flags[8]);
    }

    public static synchronized void main(String[] args) {
        heapPaths();
        Class<?>[] types = {String.class, int.class, long.class, int[].class, String[][].class};
        for (int i = 0; i < 2000; i++) {
            Class<?> type = types[i % types.length];
            Object a = allocate(type, i % 7);
            check(component(a.getClass()) == type && java.lang.reflect.Array.getLength(a) == i % 7);
        }
        check(component(String.class) == null);
        try { allocate(int.class, -1); throw new AssertionError(); }
        catch (NegativeArraySizeException expected) {}
        try { allocate(void.class, 2); throw new AssertionError(); }
        catch (IllegalArgumentException expected) {}
        try { allocate(null, 1); throw new AssertionError(); }
        catch (NullPointerException expected) {}
        Object[] objects = new Object[1];
        String[] strings = {"first"};
        int[][] ints = {{1}};
        Object[][] rows = {objects};
        Object[] inputs = {objects, strings, ints, rows, null};
        for (int i = 0; i < 2000; i++) {
            Object value = inputs[i % inputs.length];
            check(cast(value) == value);
            replace(objects, 0, value);
            check(objects[0] == value);
        }

        // Reuse the same code after switching from Object[] to narrower arrays.
        check(replace(strings, 0, "second") == "first");
        reject(strings, objects);
        reject(rows, "wrong rank");
        reject(ints, new long[1]);
        check(replace(ints, 0, null) != null);
        check(replace(ints, 0, new int[2]) == null);
        try { cast(new int[1]); throw new AssertionError(); }
        catch (ClassCastException expected) {}
        try { cast("plain object"); throw new AssertionError(); }
        catch (ClassCastException expected) {}
        try { replace(strings, 1, objects); throw new AssertionError(); }
        catch (ArrayIndexOutOfBoundsException expected) {}
        try { replace(null, 0, null); throw new AssertionError(); }
        catch (NullPointerException expected) {}

        // Neither creating nor cloning these arrays may initialize the component.
        Late[] late = new Late[2];
        Other[] other = new Other[2];
        Late[] clone = late.clone();
        System.gc();
        check(initialized == 0);
        reject(clone, objects);
        Late first = new Late();
        check(initialized == 1);
        Late[] loaded = new Late[1];
        Parent[] parents = new Parent[1];
        Marker[] markers = new Marker[1];
        replace(loaded, 0, first);
        replace(parents, 0, first);
        replace(markers, 0, first);
        check(loaded[0] == first && parents[0] == first && markers[0] == first);
        reject(loaded, new Parent());
        reject(markers, new Parent());
        replace(late, 0, first);
        System.arraycopy(late, 0, clone, 0, 2);
        check(clone[0] == first);
        try { System.arraycopy(late, 0, other, 0, 2); throw new AssertionError(); }
        catch (ArrayStoreException expected) { check(other[0] == null); }
        try { System.arraycopy(new Object[]{null, objects}, 0, clone, 0, 2); throw new AssertionError(); }
        catch (ArrayStoreException expected) { check(clone[0] == null && clone[1] == null); }
        System.out.println("ArrayTypeProbe passed");
    }
}
