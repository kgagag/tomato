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

    public static synchronized void main(String[] args) {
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
