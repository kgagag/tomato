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
        hashMap();
        collections();
        sharedCollections();
        System.out.println("CollectionProbe passed");
    }
}
