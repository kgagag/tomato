import java.lang.reflect.Field;
import sun.misc.Unsafe;

// Alternate targets at the same call sites after the first layout becomes hot.
public class AtomicAccessProbe {
    static final Unsafe U = UnsafeProbe.unsafe();
    static final Object ROOT = new Object();
    static class Base { volatile Object first, second; }
    static class Child extends Base { volatile Object third; }
    static final class Other { volatile Object ref; }
    static final class Counters { volatile long count; volatile int index; }
    static class Node { int key; }
    static final class Marker extends Node {}

    static boolean swap(Object owner, long offset, Object old, Object value) {
        return U.compareAndSwapObject(owner, offset, old, value);
    }

    static void put(Object owner, long offset, Object value) {
        U.putObjectVolatile(owner, offset, value);
    }

    static Object read(Object owner, long offset) {
        return U.getObjectVolatile(owner, offset);
    }

    static Object root() { return ROOT; }

    static int buckets(Object[] table, Object marker, long base, long scale, boolean collect) {
        int sum = 0;
        for (int i = 0; i < 32; i++) {
            long offset = base + (i & 1) * scale;
            U.putObjectVolatile(table, offset, marker);
            synchronized (table) {
                if (collect && i == 16) {
                    System.gc();
                    check(Thread.holdsLock(table));
                    synchronized (table) { table.notifyAll(); }
                }
                sum += ((Node) U.getObjectVolatile(table, offset)).key;
            }
        }
        return sum;
    }

    static void checkBuckets() {
        Node[] nodes = new Node[2];
        Node node = new Node();
        Marker marker = new Marker();
        node.key = 3;
        marker.key = 7;
        long base = U.arrayBaseOffset(Node[].class);
        long scale = U.arrayIndexScale(Node[].class);
        for (int i = 0; i < 256; i++) {
            check(buckets(nodes, node, base, scale, false) == 96);
            check(buckets(nodes, marker, base, scale, i == 200) == 224);
        }
        check(nodes[0] == marker && nodes[1] == marker && !Thread.holdsLock(nodes));
        try { buckets(nodes, null, base, scale, false); throw new AssertionError(); }
        catch (NullPointerException expected) {}
        check(!Thread.holdsLock(nodes));
        Object[] objects = new Object[2];
        try { buckets(objects, new Object(), U.arrayBaseOffset(Object[].class),
                U.arrayIndexScale(Object[].class), false); throw new AssertionError(); }
        catch (ClassCastException expected) {}
        check(!Thread.holdsLock(objects));
        if ("Tomato".equals(System.getProperty("java.vm.name"))) {
            Marker[] narrow = new Marker[2];
            try { buckets(narrow, node, base, scale, false); throw new AssertionError(); }
            catch (ArrayStoreException expected) {}
            check(narrow[0] == null);
            try { buckets(nodes, node, base, 1, false); throw new AssertionError(); }
            catch (IllegalArgumentException expected) {}
            check(nodes[0] == node && nodes[1] == marker);
        }
    }

    static void check(boolean ok) {
        if (!ok) throw new AssertionError();
    }

    static void cycle(Object target, long off, Object value) {
        put(target, off, value);
        check(!swap(target, off, null, null));
        check(swap(target, off, value, null));
        check(swap(target, off, null, value));
    }

    static void count(Counters c, long wide, long narrow, int i) {
        long expected = (1L << 40) + i;
        U.putLongVolatile(c, wide, expected);
        U.putOrderedInt(c, narrow, i);
        check(!U.compareAndSwapLong(c, wide, i, -1));
        check(U.compareAndSwapLong(c, wide, expected, expected+1));
        check(!U.compareAndSwapInt(c, narrow, i+1, -1));
        check(U.compareAndSwapInt(c, narrow, i, i+1));
        check(c.count == expected+1 && c.index == i+1);
    }

    // Only Tomato defines checked exceptions for these invalid Unsafe accesses.
    static void guards(String[] values, long base, Child c, long first) throws Exception {
        cycle(c, first, values);
        try { cycle(c, first+(1L<<32), "b"); throw new AssertionError(); }
        catch (IllegalArgumentException expected) {}
        check(c.first == values);
        for (long bad : new long[]{-1L, 0L, base+1, base+4, base+(1L<<31), base+(1L<<32)}) {
            try { read(values, bad); throw new AssertionError(); }
            catch (IllegalArgumentException expected) {}
            try { cycle(values, bad, "b"); throw new AssertionError(); }
            catch (IllegalArgumentException expected) {}
            try { swap(values, bad, "a", null); throw new AssertionError(); }
            catch (IllegalArgumentException expected) {}
            check(values[0] == "a");
        }
        try { cycle(values, base, new Object()); throw new AssertionError(); }
        catch (ArrayStoreException expected) {}
        try { swap(values, base, "a", new Object()); throw new AssertionError(); }
        catch (ArrayStoreException expected) {}
        check(values[0] == "a");
        Field f = AtomicAccessProbe.class.getDeclaredField("ROOT");
        Object replacement = new Object();
        U.putObjectVolatile(U.staticFieldBase(f), U.staticFieldOffset(f), replacement);
        System.gc();
        check(root() == replacement);
    }

    public static void main(String[] args) throws Exception {
        checkBuckets();
        Child c = new Child();
        Other other = new Other();
        Counters counters = new Counters();
        long wide = U.objectFieldOffset(Counters.class.getDeclaredField("count"));
        long narrow = U.objectFieldOffset(Counters.class.getDeclaredField("index"));
        long first = U.objectFieldOffset(Base.class.getDeclaredField("first"));
        long second = U.objectFieldOffset(Base.class.getDeclaredField("second"));
        long third = U.objectFieldOffset(Child.class.getDeclaredField("third"));
        long ref = U.objectFieldOffset(Other.class.getDeclaredField("ref"));
        String[] strings = new String[1];
        int[][] rows = new int[1][];
        int[] row = {7};
        long base = U.arrayBaseOffset(String[].class);
        long rowBase = U.arrayBaseOffset(int[][].class);
        Object original = ROOT;
        for (int i = 0; i < 2048; i++) {
            check(root() == original);
            count(counters, wide, narrow, i);
            cycle(c, first, row);
            if (i >= 1024) {
                cycle(c, second, strings);
                cycle(c, third, other);
                cycle(other, ref, c);
                cycle(strings, base, "a");
                cycle(rows, rowBase, row);
                check(read(strings, base) == "a" && read(rows, rowBase) == row);
                check(other.ref == c && c.second == strings && c.third == other);
            }
            if (i == 1536) System.gc();
            check(c.first == row);
        }
        if ("Tomato".equals(System.getProperty("java.vm.name"))) guards(strings, base, c, first);
        System.out.println("AtomicAccessProbe passed");
    }
}
