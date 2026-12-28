import java.util.HashMap;

public final class RelocationProbe {
    static class Node {
        int value;
        Node next;
        Node(int value) { this.value = value; }
    }

    static Node root;

    static void putInts(Object[] dst, int i) { dst[i] = new int[i + 1]; }
    static void putRefs(Object[] dst, int i) { dst[i] = new Number[i + 1]; }

    static void matrices() {
        int[][] ints = new int[16][];
        Number[][] refs = new Number[16][];
        Object[][] wider = new Object[16][];
        for (int i = 0; i < 32768; i++) {
            putInts(ints, i & 15);
            putRefs(refs, i & 15);
        }
        System.gc();
        for (int i = 0; i < 16; i++) {
            putRefs(wider, i);
            if (ints[i].length != i + 1 || refs[i].length != i + 1 ||
                wider[i].getClass() != Number[].class) throw new AssertionError("array type");
        }
        // The same hot store must reject a different primitive, rank or narrower component.
        try { putInts(new long[1][], 0); throw new AssertionError("primitive"); }
        catch (ArrayStoreException expected) {}
        try { putInts(new int[1][][], 0); throw new AssertionError("rank"); }
        catch (ArrayStoreException expected) {}
        try { putRefs(new Integer[1][], 0); throw new AssertionError("component"); }
        catch (ArrayStoreException expected) {}
    }

    // A virtual hashCode call can use a different JIT entry from identityHashCode.
    static int virtualHash(Object key) { return key.hashCode(); }

    static void verify(Node node, Node[] refs, HashMap<Node, Integer> map, int hash) {
        if (node != root || node != refs[0] || node.next != refs[1] ||
            node.next.next != node || node.value != 41 || node.next.value != 42 ||
            System.identityHashCode(node) != hash || virtualHash(node) != hash ||
            map.get(node) != 42) throw new AssertionError("stale reference or hash");
    }

    static void relocate() {
        for (int pass = 0; pass < 12; ++pass) {
            root = new Node(-1);
            Node a = new Node(41);
            root = a;
            a.next = new Node(42);
            a.next.next = a;
            Node[] refs = {a, a.next, a};
            int hash = System.identityHashCode(a);
            HashMap<Node, Integer> map = new HashMap<>();
            map.put(a, 42);
            for (int i = 0; i < 1024; i++) verify(a, refs, map, hash);
            synchronized (a.next) {
                System.gc();
                if (!Thread.holdsLock(a.next)) throw new AssertionError("monitor");
                verify(a, refs, map, hash);
            }
            System.gc();
            verify(a, refs.clone(), map, hash);
        }
    }

    static int access(int[] big, int index, Node[] nodes) {
        int sum = 0;
        for (int i = 0; i < nodes.length; ++i) sum += nodes[i].value;
        return sum + big[index] + big[0];
    }

    // Opt-in. Touch only a few pages of the large arrays, never fill the heap.
    static void large() {
        int index = 1 << 30;
        int[] big = new int[index + 1];
        big[0] = 11;
        big[index] = 23;
        byte[][] padding = new byte[13][];
        for (int i = 0; i < padding.length; i++) {
            padding[i] = new byte[1 << 30];
            padding[i][0] = (byte)i;
        }
        Node[] nodes = new Node[8192];
        for (int i = 0; i < nodes.length; ++i) nodes[i] = new Node(i);
        for (int i = 0; i < 256; i++)
            if (access(big, index, nodes) != 8191 * 4096 + 34) throw new AssertionError("offset");
        for (int i = 0; i < padding.length; ++i)
            if (padding[i][0] != i) throw new AssertionError("alias");
    }

    public static void main(String[] args) {
        if (args.length == 0) {
            matrices();
            relocate();
        } else {
            large();
        }
        System.out.println("tomato/test/RelocationProbe passed");
    }
}
