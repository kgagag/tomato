// Data races can expose stale values. They cannot invent values or corrupt a neighbour.
public class RacyAccessProbe {
    static final int N = 8192;
    static void check(boolean ok) {
        if (!ok) throw new AssertionError();
    }

    static class Cell {
        int a, b;
        Object ref;
        long wide;
    }

    static void causality() throws Exception {
        final Cell[] cells = new Cell[N];
        for (int i = 0; i < N; ++i) {
            Cell c = new Cell();
            c.a = c.b = 42;
            c.wide = -1;
            c.ref = cells;
            cells[i] = c;
        }
        for (int i = 0; i < N; ++i) cells[i] = null;
        System.gc();
        for (int i = 0; i < N; ++i) {
            Cell c = cells[i] = new Cell();
            check(c.a == 0 && c.b == 0 && c.wide == 0 && c.ref == null);
        }
        System.out.println("tomato/test/DefaultInitialization passed");

        Thread t = new Thread() {
            public void run() {
                for (Cell c : cells) c.a = c.b;
            }
        };
        t.start();
        for (Cell c : cells) c.b = c.a;
        t.join();
        for (Cell c : cells) check(c.a == 0 && c.b == 0);
        System.out.println("tomato/test/NoSelfJustifyingWrites passed");
    }

    static class Packed {
        byte a, b;
        short s;
        final byte[] bytes = new byte[2];
    }

    static void neighbours() throws Exception {
        final Packed pair = new Packed();
        Thread t = new Thread() {
            public void run() {
                for (int i = 0; i < N; ++i) {
                    if (pair.a != (byte) i || pair.bytes[0] != (byte) i) return;
                    pair.a++;
                    pair.bytes[0]++;
                }
                pair.s = 42;
            }
        };
        t.start();
        for (int i = 0; i < N; ++i) {
            check(pair.b == (byte) i && pair.bytes[1] == (byte) i);
            pair.b++;
            pair.bytes[1]++;
        }
        t.join();
        check(pair.s == 42 && pair.a == (byte) N && pair.b == (byte) N);
        check(pair.bytes[0] == (byte) N && pair.bytes[1] == (byte) N);
        System.out.println("tomato/test/AdjacentByteWrites passed");
    }

    static final long A = 0x1122334455667788L, B = ~A;
    static final double C = 1.234567, D = -9876.54321;
    static class Wide {
        volatile long number = A;
        volatile double price = C;
    }
    static void wide() throws Exception {
        final Wide shared = new Wide();
        Thread t = new Thread() {
            public void run() {
                for (int i = 0; i < N; ++i) {
                    shared.number = (i & 1) == 0 ? A : B;
                    shared.price = (i & 1) == 0 ? C : D;
                }
            }
        };
        t.start();
        for (int i = 0; i < N; i++) {
            long n = shared.number;
            double p = shared.price;
            check((n == A || n == B) && (p == C || p == D));
        }
        t.join();
        check(shared.number == B && shared.price == D);
        System.out.println("tomato/test/VolatileWideAtomicity passed");
    }

    // A racing copy may see a mixture of old and new elements, but no torn int.
    static void arrayCopy() throws Exception {
        final int a = 0x55aa55aa, b = ~a;
        final int[] src = new int[101], dst = new int[103];
        for (int i = 0; i < src.length; i++) src[i] = a;
        Thread writer = new Thread() {
            public void run() {
                for (int n = 0; n < 512; n++) {
                    int value = (n & 1) == 0 ? a : b;
                    for (int i = 0; i < src.length; i++) src[i] = value;
                }
            }
        };
        writer.start();
        for (int n = 0; n < 512; n++) {
            System.arraycopy(src, 0, dst, 1, src.length);
            for (int i = 1; i <= src.length; i++) check(dst[i] == a || dst[i] == b);
            check(dst[0] == 0 && dst[dst.length - 1] == 0);
        }
        writer.join();
        System.arraycopy(src, 0, dst, 1, src.length);
        for (int i = 1; i <= src.length; i++) check(dst[i] == b);
        System.out.println("tomato/test/AtomicArrayCopy passed");
    }

    public static void main(String[] args) throws Exception {
        causality();
        neighbours();
        wide();
        arrayCopy();
    }
}
