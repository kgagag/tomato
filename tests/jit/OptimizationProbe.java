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
    }
}
