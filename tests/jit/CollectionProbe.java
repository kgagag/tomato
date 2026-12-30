import java.util.ConcurrentModificationException;
import java.util.HashMap;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReferenceArray;

public class CollectionProbe {
    static void check(boolean ok) {
        if (!ok) throw new AssertionError();
    }

    // Compile with a cold virtual call, then take it on a subclass on every iteration.
    static class Parent {
        int adjust(int n) { return n + 1; }
        int apply(boolean take, int n) { return take ? adjust(n) : n; }
    }
    static final class Child extends Parent {
        int adjust(int n) { return n - 1; }
    }

    static final class Counter {
        int writes;
        volatile long total;
        volatile Object last;

        synchronized int add(int divisor) {
            writes++;
            total += 1L << 35;
            last = this;
            if (divisor == 0) {
                System.gc();
                check(Thread.holdsLock(this));
            }
            return 84 / divisor;
        }

        synchronized int nested(int divisor) {
            return add(divisor) + 1;
        }
    }

    static int call(Counter c, int d) { return c.nested(d); }

    static void monitors() throws Exception {
        Counter c = new Counter();
        for (int i = 0; i < 2000; i++) check(call(c, 2) == 43);
        try {
            call(c, 0);
            throw new AssertionError();
        } catch (ArithmeticException expected) {
            check(!Thread.holdsLock(c) && c.writes == 2001);
        }
        synchronized (c) {
            check(call(c, 3) == 29 && Thread.holdsLock(c));
        }
        check(!Thread.holdsLock(c));
        // Warm this thread's JIT on a different receiver before competing for c.
        Thread worker = new Thread(() -> {
            Counter other = new Counter();
            for (int i = 0; i < 800; i++) call(other, 3);
            call(c, 3);
        });
        synchronized (c) {
            worker.start();
            while (worker.getState() != Thread.State.BLOCKED) {
                check(worker.isAlive());
                Thread.yield();
            }
            System.gc();
            check(c.writes == 2002);
        }
        worker.join();
        check(c.writes == 2003 && c.total == (2003L << 35) && c.last == c);
    }

    // One-shot OSR. A temporary slot changes type, while only catch uses the saved reference.
    static int loop(int end, int fail, int[] saved) {
        int sum = 0;
        for (int i = 0; ; i++) {
            try {
                if (i == end) return sum;
                if ((i & 1) == 0) {
                    Object tmp = System.out;
                    sum += tmp == null ? 0 : 1;
                } else {
                    int tmp = i - fail;
                    sum += 1 / tmp;
                }
            } catch (ArithmeticException expected) {
                return saved[0];
            }
        }
    }

    static void atomics() {
        AtomicInteger count = new AtomicInteger();
        AtomicLong bits = new AtomicLong();
        AtomicReferenceArray<Object> refs = new AtomicReferenceArray<>(2);
        for (int i = 0; i < 1500; i++) {
            long v = (1L << 40) + i;
            count.lazySet(-i);
            bits.lazySet(v);
            check(!count.compareAndSet(1, 2) && count.compareAndSet(-i, i));
            check(!bits.compareAndSet(i, 0) && bits.compareAndSet(v, -v));
            check(count.get() == i && bits.get() == -v);
            int index = i & 1;
            refs.lazySet(index, bits);
            check(!refs.compareAndSet(index, null, count));
            check(refs.compareAndSet(index, bits, null) && refs.get(index) == null);
        }
    }

    static Object lookup(HashMap<Object, Object> map, Object key) {
        return map.get(key);
    }

    static Object insert(HashMap<Object, Object> map, Object key, Object value) {
        return map.put(key, value);
    }

    static class Link {
        final int id;
        Link tail;
        Link(int id, Link tail) { this.id = id; this.tail = tail; }
    }

    static final class OtherLink extends Link {
        OtherLink(int id, Link tail) { super(id, tail); }
    }

    static Link find(Link head, int id) {
        for (Link p = head; p != null; p = p.tail)
            if (p.id == id) return p;
        return null;
    }

    static int search(Link[] heads, int[] wanted) {
        int found = 0;
        for (int i = 0; i < heads.length; i++)
            if (find(heads[i], wanted[i]) != null) found++;
        return found;
    }

    static void linkedSearch() {
        Link end = new Link(9, null);
        Link head = new Link(1, new Link(2, end));
        Link[] heads = new Link[128];
        int[] wanted = new int[heads.length];
        for (int i = 0; i < heads.length; i++) {
            heads[i] = head;
            wanted[i] = i % 2 == 0 ? 1 : 9;
        }
        for (int i = 0; i < 200; i++) check(search(heads, wanted) == heads.length);
        // A single search crosses the poll budget. Later searches must resume at the right index.
        Link deep = end;
        for (int i = 0; i < 4300; i++) deep = new Link(0, deep);
        heads[3] = deep;
        heads[5] = new OtherLink(0, end);
        heads[7] = null;
        wanted[9] = -1;
        System.gc();
        check(search(heads, wanted) == heads.length - 2);
        head.tail = null;
        check(search(heads, wanted) == heads.length / 2 + 2);
    }

    static int update(HashMap<String, Object> map, String[] keys, Object[] values, Object[] expected) {
        int errors = 0;
        for (int i = 0; i < keys.length; i++) {
            if (map.put(keys[i], values[i]) != expected[i]) errors++;
        }
        return errors;
    }

    static void updateLoop() {
        HashMap<String, Object> map = new HashMap<>(256);
        String[] keys = new String[256];
        Object[] before = new Object[keys.length], after = new Object[keys.length];
        for (int i = 0; i < keys.length; i++) {
            keys[i] = "slot" + i;
            before[i] = new Object();
            after[i] = new Object();
            map.put(keys[i], before[i]);
        }
        for (int r = 0; r < 100; r++) {
            check(update(map, keys, after, before) == 0);
            check(update(map, keys, before, after) == 0);
        }
        // If an update is committed twice on a failed comparison, the second put sees after[97].
        Object[] expected = before.clone();
        expected[97] = after[97];
        keys[108] = new String(keys[108]);
        map.remove(keys[123]);
        expected[123] = null;
        check(update(map, keys, after, expected) == 1);
        System.gc();
        for (int i = 0; i < keys.length; i++) check(map.get(keys[i]) == after[i]);
        // Java evaluates put before indexing the right-hand side, even when that access throws.
        try {
            update(map, keys, before, java.util.Arrays.copyOf(after, 129));
            throw new AssertionError("missing bounds check");
        } catch (ArrayIndexOutOfBoundsException expectedException) {}
        for (int i = 0; i < keys.length; i++) check(map.get(keys[i]) == (i <= 129 ? before[i] : after[i]));
    }

    static int addAll(HashMap<String, Object> map, String[] keys, Object[] values) {
        int replaced = 0;
        for (int i = 0; i < keys.length; i++)
            if (map.put(keys[i], values[i]) != null) replaced++;
        return replaced;
    }

    static void insertLoop() {
        String[] keys = new String[320];
        Object[] values = new Object[keys.length], expected = new Object[keys.length];
        for (int i = 0; i < keys.length; i++) {
            keys[i] = "insert" + i;
            values[i] = new Object();
            keys[i].hashCode();
        }
        HashMap<String, Object> map = new HashMap<>(512);
        for (int i = 0; i < 50; i++) {
            map.clear();
            check(addAll(map, keys, values) == 0 && map.size() == keys.length);
        }
        // Exact hash collision, then an equal key with a different identity.
        keys[128] = "Aa";
        keys[129] = "BB";
        keys[192] = new String(keys[128]);
        map = new HashMap<>();
        check(addAll(map, keys, values) == 1 && map.size() == keys.length - 1);
        check(map.get("Aa") == values[192] && map.get("BB") == values[129]);
        expected[192] = values[128];
        expected[224] = values[224]; // a replayed insertion would hide this mismatch
        map.clear();
        check(update(map, keys, values, expected) == 1);
        check(map.size() == keys.length - 1);
        map.clear();
        try {
            update(map, keys, values, new Object[258]);
            throw new AssertionError("missing bounds check after insertion");
        } catch (ArrayIndexOutOfBoundsException expectedException) {}
        System.gc();
        check(map.size() == 258 && !map.containsKey(keys[259]));
        for (int i = 0; i <= 258; i++)
            check(map.get(keys[i]) == values[i == 128 ? 192 : i]);
    }

    // A bucket can still be a tree after shrinking to seven entries. Appending to
    // its linked list alone makes the new entry invisible to tree-based remove.
    static void insertIntoSmallTree() {
        HashMap<String, Object> map = new HashMap<>(512);
        String[] keys = new String[256];
        Object[] values = new Object[keys.length], empty = new Object[keys.length];
        for (int i = 0; i < keys.length; i++) {
            keys[i] = String.valueOf((char) (i + 2));
            values[i] = new Object();
            keys[i].hashCode();
        }
        for (int i = 0; i < 100; i++) {
            map.clear();
            check(update(map, keys, values, empty) == 0);
        }
        map.clear();
        String[] bucket = new String[11];
        for (int i = 0; i < bucket.length; i++) {
            bucket[i] = String.valueOf((char) (1 + 512 * i));
            bucket[i].hashCode();
        }
        for (int i = 0; i < 10; i++) map.put(bucket[i], values[i]);
        for (int i = 9; i >= 7; i--) map.remove(bucket[i]);
        keys[135] = bucket[10];
        check(update(map, keys, values, empty) == 0);
        check(map.remove(keys[135]) == values[135] && map.size() == 262);
    }

    static void hashMap() {
        HashMap<Object, Object> map = new HashMap<>(16);
        // Different hashes in the same bucket, then a true hash collision.
        String[] keys = {"a", "q", "A", "Q", "Aa", "BB"};
        for (String k : keys) check(insert(map, k, k) == null);
        for (int i = 0; i < 600; i++) {
            String k = keys[i % keys.length];
            check(lookup(map, k) == k);
            check(insert(map, k, k) == k);
        }
        check(lookup(map, new String("BB")) == keys[5]);
        check(insert(map, keys[1], null) == keys[1]);
        for (int i = 0; i < 400; i++) {
            check(map.containsKey(keys[1]) && !map.containsKey("missing"));
            check(map.getOrDefault(keys[1], "default") == null);
            check(map.getOrDefault("missing", "default") == "default");
        }
        check(map.putIfAbsent(keys[1], keys[1]) == null);
        check(map.putIfAbsent(keys[1], "ignored") == keys[1]);
        check(lookup(map, "missing") == null);
        check(insert(map, "", null) == null && map.containsKey(""));
        check(insert(map, null, "null") == null && lookup(map, null) == "null");
        Iterator<Object> iter = map.keySet().iterator();
        check(insert(map, "b", "v") == null);
        try {
            iter.next();
            throw new AssertionError("missing modCount");
        } catch (ConcurrentModificationException expected) {}

        // Repeated resizing and GC must retain the actual stored references.
        String[] names = new String[4096];
        for (int i = 0; i < names.length; i++) {
            String k = "item" + i;
            names[i] = k;
            check(insert(map, k, k) == null);
        }
        System.gc();
        check(map.size() == names.length + 9);
        for (String k : names) check(lookup(map, k) == k);

        // The same compiled call sites must still honor LinkedHashMap hooks.
        LinkedHashMap<Object, Object> linked = new LinkedHashMap<>(16, 0.75f, true);
        for (String k : keys) insert(linked, k, k);
        check(lookup(linked, keys[0]) == keys[0]);
        check(linked.keySet().iterator().next() == keys[1]);
    }

    static void collections() {
        ConcurrentHashMap<Integer, Integer> map = new ConcurrentHashMap<>();
        LinkedHashMap<Integer, Integer> linked = new LinkedHashMap<>(16, 0.75f, true);
        ConcurrentLinkedQueue<Integer> queue = new ConcurrentLinkedQueue<>();
        for (int i = 0; i < 8192; i++) {
            map.put(i, i);
            linked.put(i, i);
            queue.offer(i);
        }
        for (int i = 8191; i >= 0; i--) {
            check(map.put(i, -i) == i && map.get(i) == -i);
            check(linked.put(i, -i) == i);
            check(queue.poll() == 8191 - i);
        }
        int key = 8191;
        for (int i : linked.keySet()) check(i == key--);
        check(key == -1 && queue.isEmpty() && map.size() == 8192);
    }

    static void sharedCollections() throws InterruptedException {
        ConcurrentHashMap<Integer, Integer> map = new ConcurrentHashMap<>();
        ConcurrentLinkedQueue<Integer> queue = new ConcurrentLinkedQueue<>();
        Counter counter = new Counter();
        Thread[] writers = new Thread[4];
        for (int i = 0; i < writers.length; i++) {
            int start = i * 1024;
            writers[i] = new Thread(() -> {
                for (int key = start; key < start + 1024; key++) {
                    check(map.put(key, key) == null);
                    queue.offer(key);
                    counter.add(2);
                }
            });
            writers[i].start();
        }
        for (Thread writer : writers) writer.join();
        check(counter.writes == 4096 && map.size() == 4096);
        boolean[] seen = new boolean[4096];
        for (int i = 0; i < seen.length; i++) {
            int key = queue.poll();
            check(!seen[key] && map.get(key) == key);
            seen[key] = true;
        }
        check(queue.isEmpty());
    }

    public static synchronized void main(String[] args) throws Exception {
        Parent p = new Child();
        for (int i = 0; i < 2000; i++) check(p.apply(false, i) == i);
        for (int i = 0; i < 2000; i++) check(p.apply(true, i) == i - 1);
        check(new Parent().apply(true, 2) == 3);
        monitors();
        atomics();
        check(loop(20000, 16001, new int[]{73}) == 73);
        check(loop(20000, 22001, new int[]{44}) == 10000);
        linkedSearch();
        hashMap();
        updateLoop();
        insertLoop();
        insertIntoSmallTree();
        collections();
        sharedCollections();
        System.out.println("CollectionProbe passed");
    }
}
