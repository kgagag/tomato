public final class AllocationProbe {
    static int initialized;
    static final class Lazy {
        static { initialized++; }
    }

    static Class<?> literal() { return Lazy.class; }
    static Class<?> arrayLiteral() { return Lazy[][].class; }

    interface Op { int apply(int x); }
    static class Add implements Op { public int apply(int x) { return x + 3; } }
    static class Twice extends Add { public int apply(int x) { return x * 2; } }
    static class Third extends Add { public int apply(int x) { return x - 9; } }

    static int dispatch(Op op, int x) { return op.apply(x); }
    static int virtual(Add op, int x) { return op.apply(x); }

    static final class Box {
        final int n;
        final int[] data;
        Box(int n) {
            this.n = n;
            this.data = new int[] {n + 1};
        }
    }

    static int boxes(int n) {
        Box[] boxes = new Box[n];
        for (int i = 0; i < n; i++) boxes[i] = new Box(i);
        return boxes[n - 1].data[0] + boxes[0].n;
    }

    static int rows(int n) {
        int[][] a = new int[n][];
        a[0] = new int[n];
        return a[0].length;
    }

    static void store(Object[] array, Object value) { array[0] = value; }

    static Object identity(Object value) { return value; }
    static Object asObject(Object value) { return identity(value); }

    // Keep a newly allocated object live and change a field before a possible GC.
    static int pressure(Box counter, int len) {
        int old = counter.data[0];
        counter.data[0] = old + 1;
        Box live = new Box(old);
        byte[] bytes = new byte[len];
        return bytes.length + live.data[0];
    }

    public static void main(String[] args) {
        Class<?> token = literal();
        Class<?> arrayToken = arrayLiteral();
        Add a = new Add(), b = new Twice(), c = new Third();
        Box counter = new Box(0);
        Box[] array = new Box[1];
        for (int i = 0; i < 8; i++) {
            Add op = (i & 1) == 0 ? a : b;
            System.out.println(dispatch(op, i) + virtual(op, i));
            System.out.println(boxes(30) + rows(5) + pressure(counter, 10));
            System.out.println(token == literal() && arrayToken == arrayLiteral());
            store(array, counter);
        }
        System.out.println(asObject(a) == a);
        System.out.println(asObject(array) == array);
        System.out.println(asObject(null) == null);
        System.out.println(asObject(counter) == counter);
        System.out.println(asObject(array) == array);
        System.out.println(dispatch(c, 15) + virtual(c, 15));
        store(array, null);
        try { store(array, a); }
        catch (ArrayStoreException expected) { System.out.println(array[0] == null); }
        try { pressure(counter, -1); }
        catch (NegativeArraySizeException expected) { System.out.println(counter.data[0]); }
        int total = 0;
        for (int i = 0; i < 600; i++) total += pressure(counter, 16384);
        System.out.println(total + counter.data[0]);
        System.out.println(boxes(8000));
        System.out.println(token == literal() && arrayToken == arrayLiteral());
        System.out.println(initialized);
        new Lazy();
        System.out.println(initialized);
    }
}
