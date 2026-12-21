// No JDK collection or string methods in the compiled paths.
final class GenericProbe {
    interface Transform {
        int apply(int x, int divisor);
    }

    static class Meter {
        int updates;
        long sum;
    }

    static final class Scale extends Meter implements Transform {
        public int apply(int x, int divisor) {
            updates++;
            sum += x;
            return divide(x, divisor) + updates;
        }

        private int divide(int x, int divisor) {
            sum++;
            return x / divisor;
        }
    }

    static final class Other implements Transform {
        public int apply(int x, int divisor) { return x - divisor; }
    }

    static int transform(Transform t, int x, int divisor) {
        return 7 + t.apply(x, divisor) * 3;
    }

    static final class Cell {
        final int key;
        final int data;
        final Cell next;
        Cell(int key, Cell next) {
            this.key = key;
            this.data = 3 * key;
            this.next = next;
        }
    }

    static final class Index {
        final Cell[] heads = new Cell[4];
        int find(int key) {
            for (Cell c = heads[key & 3]; c != null; c = c.next) {
                if (c.key == key) return c.data;
            }
            return -1;
        }
    }

    static int query(Index index, int[] keys) {
        int sum = 0;
        for (int i = 0; i < keys.length; i++) sum += index.find(keys[i]);
        return sum;
    }

    static final class Buffer {
        final char[] data = new char[256];
        int used;
        Buffer put(char c) {
            data[used++] = c;
            return this;
        }
    }

    static int emit(Buffer b, int n) {
        for (int i = 0; i < n; i++) b.put((char) i).put((char) (i + 2));
        return b.data[b.used - 1];
    }

    static int transfer(Object src, Object dst, int n) {
        System.arraycopy(src, 0, dst, 1, n);
        return n;
    }

    static long bits(int x, long y) {
        return Float.floatToRawIntBits(Float.intBitsToFloat(x))
            ^ Double.doubleToRawLongBits(Double.longBitsToDouble(y));
    }

    static void run() {
        Scale scale = new Scale();
        System.out.println(transform(scale, 8, 2));
        System.out.println(transform(scale, 9, 3));
        // Restore both inlined frames. The two updates before idiv must happen exactly once.
        try { transform(scale, 10, 0); }
        catch (ArithmeticException expected) { System.out.println(scale.sum + scale.updates); }
        System.out.println(transform(new Other(), 20, 4));
        System.out.println(transform(scale, 24, 8));

        Index index = new Index();
        for (int i = 0; i < 12; i++) index.heads[i & 3] = new Cell(i, index.heads[i & 3]);
        int[] keys = {7, 8, 3, 55, 9, 1, 10, 11, 0, 2};
        for (int i = 0; i < 3; i++) System.out.println(query(index, keys));

        Buffer b = new Buffer();
        System.out.println(emit(b, 32));
        System.out.println(emit(b, 64));
        try { emit(b, 64); }
        catch (ArrayIndexOutOfBoundsException expected) { System.out.println(b.used); }

        int[] numbers = {4, 5, 6, 7};
        for (int i = 0; i < 3; i++) {
            System.out.println(transfer(numbers, numbers, 3) + numbers[3]);
            System.out.println(bits(0x80000000 + i, 0x4000000000000000L + i));
        }
        try { transfer(numbers, numbers, 4); }
        catch (ArrayIndexOutOfBoundsException expected) { System.out.println(numbers[1]); }
        // A failed reference copy must leave the already copied prefix intact.
        Cell[] cells = new Cell[3];
        try { transfer(new Object[] {index.heads[0], b}, cells, 2); }
        catch (ArrayStoreException expected) { System.out.println(cells[1].key); }
    }
}
