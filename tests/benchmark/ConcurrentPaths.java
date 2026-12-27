import java.lang.reflect.Field;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicLong;
import sun.misc.Unsafe;

// Same Java 8 bytecode on both VMs. Resolve the array layout on the VM under test.
public final class ConcurrentPaths {
    static final int N = 4096;
    static final Unsafe U = unsafe();
    static final int BASE = U.arrayBaseOffset(Node[].class);
    static final int SHIFT = Integer.numberOfTrailingZeros(U.arrayIndexScale(Node[].class));

    static Unsafe unsafe() {
        try {
            Field f = Unsafe.class.getDeclaredField("theUnsafe");
            f.setAccessible(true);
            return (Unsafe) f.get(null);
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(e);
        }
    }

    static class Node {
        final int key;
        Node(int k) { key = k; }
    }

    static final class ForwardingNode extends Node {
        ForwardingNode() { super(-1); }
    }

    static final Node[] TABLE = new Node[N];
    final Node[] slots = TABLE, nodes = new Node[N];
    final Node[] oldTable = new Node[N], nextTable = new Node[2*N];
    final Node marker = new ForwardingNode();
    final AtomicLong count = new AtomicLong();
    final Integer[] keys = new Integer[N];

    ConcurrentPaths() {
        for (int i = 0; i < N; i++) {
            slots[i] = nodes[i] = new Node(i);
            keys[i] = i;
        }
    }

    static long offset(int i) { return BASE + ((long) i << SHIFT); }

    int plainRead() {
        int sum = 0;
        for (int i = 0; i < N; i++) sum += slots[i].key;
        return sum;
    }

    int staticRead() {
        int sum = 0;
        for (int i = 0; i < N; i++) sum += TABLE[i].key;
        return sum;
    }

    int tabAt() {
        int sum = 0;
        for (int i = 0; i < N; i++) sum += ((Node) U.getObjectVolatile(slots, offset(i))).key;
        return sum;
    }

    int setTabAt() {
        for (int i = 0; i < N; i++) U.putObjectVolatile(slots, offset(i), nodes[i]);
        return slots[N-1].key;
    }

    int markMoved() {
        for (int i = 0; i < N; i++) U.putObjectVolatile(oldTable, offset(i), marker);
        return oldTable[N-1].key;
    }

    // Model a one-node bucket. Keep slots stable across samples, writing the
    // forwarding marker to a separate destination so no reset is timed.
    int transfer() {
        int moved = 0;
        for (int i = 0; i < N; i++) {
            Node n = (Node) U.getObjectVolatile(slots, offset(i));
            synchronized (n) {
                if (n != U.getObjectVolatile(slots, offset(i))) throw new AssertionError(i);
                U.putObjectVolatile(nextTable, offset(i), n);
                U.putObjectVolatile(nextTable, offset(i+N), null);
                U.putObjectVolatile(oldTable, offset(i), marker);
                moved++;
            }
        }
        return moved;
    }

    int casTabAt() {
        int hits = 0;
        for (int i = 0; i < N; i++) {
            if (U.compareAndSwapObject(slots, offset(i), nodes[i], null)) hits++;
            if (U.compareAndSwapObject(slots, offset(i), null, nodes[i])) hits++;
        }
        if (hits != 2*N) throw new AssertionError(hits);
        return hits;
    }

    int casCount() {
        long start = count.get();
        for (int i = 0; i < N; i++) {
            if (!count.compareAndSet(start+i, start+i+1)) throw new AssertionError(i);
        }
        return (int)(count.get() - start);
    }

    int locked() {
        int sum = 0;
        for (Node n : nodes) {
            synchronized (n) { sum += n.key; }
        }
        return sum;
    }

    int insert(boolean presized) {
        ConcurrentHashMap<Integer,Integer> map = presized
            ? new ConcurrentHashMap<>(N) : new ConcurrentHashMap<>();
        for (Integer key : keys) map.put(key, key);
        return map.size();
    }

    public static void main(String[] args) {
        if (args.length == 0) return;
        ConcurrentPaths b = new ConcurrentPaths();
        Compare.measure("plain_read", b::plainRead);
        Compare.measure("static_read", b::staticRead);
        Compare.measure("tab_at", b::tabAt);
        java.util.Arrays.fill(b.slots, null);
        Compare.measure("set_tab", b::setTabAt);
        Compare.measure("cas_tab_pair", b::casTabAt);
        Compare.measure("cas_count", b::casCount);
        Compare.measure("monitor", b::locked);
        Compare.measure("mark_moved", b::markMoved);
        for (Node n : b.oldTable) if (n != b.marker) throw new AssertionError();
        java.util.Arrays.fill(b.oldTable, null);
        java.util.Arrays.fill(b.nextTable, b.marker);
        Compare.measure("transfer", b::transfer);
        for (int i = 0; i < N; i++) {
            if (b.nextTable[i] != b.nodes[i] || b.nextTable[i+N] != null || b.oldTable[i] != b.marker)
                throw new AssertionError(i);
        }
        Compare.measure("put_sized", () -> b.insert(true));
        Compare.measure("put_grow", () -> b.insert(false));
        for (int i = 0; i < N; i++) if (b.slots[i] != b.nodes[i]) throw new AssertionError(i);
    }
}
