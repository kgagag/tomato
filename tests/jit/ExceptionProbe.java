// The driver stays interpreted so the tested methods get their own compiled entries.
public final class ExceptionProbe {
    static long caught(int[] counts, int divisor, long seed) {
        long saved = seed * 7;
        Object ref = counts;
        try {
            if (divisor >= 0) counts[0]++;
            return 100 / divisor;
        } catch (ArithmeticException e) {
            // Both locals are dead on the normal path after the branch.
            return ref == counts ? saved : -1;
        } finally {
            counts[1]++;
        }
    }

    static int inner(int[] counts, int[] data, int index) {
        try {
            counts[2]++;
            return data[index];
        } catch (NullPointerException e) {
            return 21;
        } finally {
            counts[3]++;
        }
    }

    static int outer(int[] counts, int[] data, int index) {
        int saved = 10 + index;
        try {
            if (index >= 0) counts[4]++;
            return 5 + inner(counts, data, index);
        } catch (ArrayIndexOutOfBoundsException e) {
            return saved;
        }
    }

    static int rethrow(int[] counts, int divisor) {
        try {
            try {
                return 99 / divisor;
            } catch (ArithmeticException e) {
                counts[5]++;
                throw e;
            }
        } catch (RuntimeException e) {
            return 45;
        }
    }

    interface Calc { int apply(int x); }
    static class Parent {
        final int value;
        protected Parent(int x) { value = x; }
    }
    static class Base extends Parent implements Calc {
        Base() { super(7); }
        public int apply(int x) { return x + 1; }
    }
    static final class Next extends Base { public int apply(int x) { return 2 * x; } }
    static final class Last extends Base { public int apply(int x) { return -x; } }

    static int byInterface(Calc op, int x) { return op.apply(x); }
    static int byClass(Base op, int x) { return op.apply(x); }

    // The same super(7) call sees three different receiver classes.
    static int construct() {
        return new Base().value + new Next().value + new Last().value;
    }

    // More calls than the inlining limit. A separate method entry can finish the chain.
    static int deep(int x) { return level1(x) + 1; }
    static int level1(int x) { return level2(x) * 3 + x * 2; }
    static int level2(int x) { return level3(x) + 1; }
    static int level3(int x) { return level4(x) + 1; }
    static int level4(int x) { return level5(x) + 1; }
    static int level5(int x) { return level6(x) + 1; }
    static int level6(int x) { return level7(x) + 1; }
    static final int[] calls = new int[1];
    static int level7(int x) {
        calls[0] = calls[0] + 1;
        return 24 / x;
    }

    interface Read { long get(long x, int[] data, double offset); }
    static class Initial implements Read {
        public long get(long x, int[] data, double offset) { return x; }
    }
    static class Changed implements Read {
        public long get(long x, int[] data, double offset) {
            long result = x + (long) offset;
            data[0]++;
            return result / data[1];
        }
    }

    static long read(Read op, long x, int[] data, double offset) {
        long saved = x + 19;
        try {
            return 100L + op.get(x, data, offset);
        } catch (ArithmeticException expected) {
            return saved;
        }
    }

    public static synchronized void main(String[] args) {
        Read first = new Initial(), later = new Changed();
        int[] values = {0, 3};
        for (int i = 1; i <= 24; i++) {
            System.out.println(deep(i));
            System.out.println(read(i <= 5 ? first : later, (1L << 38) + i, values, 7.5));
        }
        try {
            deep(0);
            throw new AssertionError("missing exception in linked method");
        } catch (ArithmeticException expected) {
            if (calls[0] != 25) throw new AssertionError("replayed write in linked method");
        }
        System.out.println(deep(2));
        values[1] = 0;
        System.out.println(read(later, 1234L, values, 0.5));
        System.out.println(values[0]);

        int[] counts = new int[6], data = {42};
        for (int i = 1; i <= 8; i++) {
            System.out.println(caught(counts, i, i));
            System.out.println(outer(counts, data, 0));
            System.out.println(rethrow(counts, i));
        }
        System.out.println(caught(counts, 0, (1L << 40) + 11));
        System.out.println(outer(counts, null, 0));
        System.out.println(outer(counts, data, 3));
        System.out.println(rethrow(counts, 0));
        for (int count : counts) System.out.println(count);

        Base a = new Base(), b = new Next(), c = new Last();
        int sum = 0;
        for (int i = 0; i < 12000; i++) {
            Base op = i < 10 ? a : b;
            sum += byInterface(op, i) + byClass(op, i);
        }
        System.out.println(sum);
        System.out.println(byInterface(a, 1) + byClass(c, 2));
        int total = 0;
        for (int i = 0; i < 400; i++) total += construct();
        System.out.println(total);
        try { byInterface(null, 7); }
        catch (NullPointerException e) { System.out.println("null"); }
    }
}
