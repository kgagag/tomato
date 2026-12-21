// Exercise the same compiled entries on different objects and after Full GC.
final class HeapProbe {
    static class Parent {
        byte small;
        long wide;
        int value;
    }

    static final class Child extends Parent {
        int value;
        char unit;
        short narrow;
        boolean flag;
        float single;
        double decimal;
        final int[][] rows = {{3, 4}, {5, 6}};
        final Child[] refs = {this, null};
        int get() { return value; }
    }

    static long fields(Parent parent, Child child, int n) {
        parent.small = (byte) n;
        parent.wide = 0x1020304050607080L + n;
        parent.value = n + 1;
        child.value = n + 3;
        child.unit = (char) n;
        child.narrow = (short) n;
        child.flag = n < 0;
        child.single = n * 0.25f;
        child.decimal = n * 0.125;
        return parent.wide + parent.small + parent.value + child.get() + child.unit
            + child.narrow + (child.flag ? 1 : 0) + (long) child.single + (long) child.decimal;
    }

    static int nested(Child child, int index) {
        child.value++;
        child.rows[1][index] = child.value;
        return child.refs[0].value + child.rows[1][index] + child.rows.length;
    }

    static int copyAndRead(int[] a, int[] b) {
        a[0]++;
        System.arraycopy(a, 0, b, 1, 1);
        return b[1];
    }

    static void run(Child child) {
        for (int n : new int[] {7, -129, -32767, 65535}) {
            System.out.println(fields(child, child, n));
            System.out.println(nested(child, n & 1));
            System.out.println(copyAndRead(child.rows[0], child.rows[1]));
        }
        // An exception must preserve the completed field write exactly once.
        for (int bad : new int[] {-1, 2, Integer.MIN_VALUE, Integer.MAX_VALUE}) {
            try { nested(child, bad); }
            catch (ArrayIndexOutOfBoundsException e) { System.out.println(child.value); }
        }
        try { nested(null, 0); }
        catch (NullPointerException e) { System.out.println("null field"); }
        System.out.println(child.rows[1][1]);
    }
}
