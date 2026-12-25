import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicReferenceArray;

public final class DirectCallProbe {
    static volatile int sequence;
    volatile long version;
    volatile Object value;
    int writes;

    long read() {
        return version + sequence + (value == null ? 1 : 0);
    }

    static Object element(AtomicReferenceArray<Object> array, int index) {
        return array.get(index);
    }

    static Object lookup(ConcurrentHashMap<Object, Object> map, Object key) {
        return map.get(key);
    }

    static int identity(Object obj) {
        return System.identityHashCode(obj);
    }

    static int hash(Object obj) {
        return obj.hashCode();
    }

    static boolean accepts(Class<?> type, Object obj) {
        return type.isInstance(obj);
    }

    static boolean assignable(Class<?> type, Class<?> other) {
        return type.isAssignableFrom(other);
    }

    // Wide parameters occupy two local slots, but only one operand stack entry.
    void update(long base, double delta, Object[] output, int index) {
        writes++;
        output[index] = value;
        writes += (int) (base + delta);
    }

    static byte narrow(long n, double d, int extra) {
        return (byte) (n + (long) d + extra);
    }

    static void checkThreadState() throws InterruptedException {
        Object lock = new Object();
        Thread worker = new Thread(() -> {
            synchronized (lock) { /* Wait for the caller to release the monitor. */ }
        });
        synchronized (lock) {
            worker.start();
            long start = System.nanoTime();
            while (worker.getState() != Thread.State.BLOCKED) {
                if (System.nanoTime() - start > 5_000_000_000L) throw new AssertionError();
                Thread.yield();
            }
            // A compiled getState must still consult the VM's live thread table.
            for (int i = 0; i < 16; i++) {
                if (worker.getState() != Thread.State.BLOCKED) throw new AssertionError();
            }
        }
        worker.join();
    }

    public static synchronized void main(String[] args) throws InterruptedException {
        DirectCallProbe p = new DirectCallProbe();
        Object[] out = new Object[1];
        AtomicReferenceArray<Object> array = new AtomicReferenceArray<>(2);
        ConcurrentHashMap<Object, Object> map = new ConcurrentHashMap<>();
        String key = "key";
        for (int i = 0; i < 16; i++) {
            sequence = i;
            p.version = (1L << 35) + i;
            p.value = (i & 1) == 0 ? key : null;
            array.set(i & 1, p.value);
            map.put(key, i);
            // Keep operands below the call arguments to check the caller's stack.
            System.out.println(77L + p.read() + narrow(126L, 1.5, i));
            p.update(i, 2.0, out, 0);
            System.out.println(out[0] == element(array, i & 1));
            System.out.println(lookup(map, key));
            System.out.println(identity(p) == hash(p));
            System.out.println(accepts(CharSequence.class, p.value));
            System.out.println(assignable(Number.class, (i & 1) == 0 ? Integer.class : String.class));
        }
        System.out.println(identity(null));
        System.out.println(hash("override"));
        System.out.println(accepts(Object[].class, new String[1]));
        System.out.println(assignable(Object[].class, int[].class));
        try { assignable(String.class, null); }
        catch (NullPointerException e) { System.out.println("null argument"); }
        try { accepts(null, key); }
        catch (NullPointerException e) { System.out.println("null receiver"); }
        // Call get directly from the interpreted driver so lookup cannot inline it.
        for (int i = 0; i < 128; i++) {
            if ((int) map.get(key) != 15) throw new AssertionError();
        }
        map.remove(key);
        System.out.println(lookup(map, key));
        try { p.update(1, 2.0, out, 1); }
        catch (ArrayIndexOutOfBoundsException e) { System.out.println(p.writes); }
        try { element(array, -1); }
        catch (IndexOutOfBoundsException e) { System.out.println("bad index"); }
        try { lookup(map, null); }
        catch (NullPointerException e) { System.out.println("null key"); }
        checkThreadState();
    }
}
