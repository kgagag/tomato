import java.lang.ref.PhantomReference;
import java.lang.ref.Reference;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.SoftReference;
import java.lang.ref.WeakReference;
import java.nio.ByteBuffer;
import java.util.WeakHashMap;

public class ReferenceProbe {
    static final Object strong = new Object();
    static final ReferenceQueue<Object> queue = new ReferenceQueue<>();
    static final WeakReference<?>[] weak = new WeakReference<?>[1000];
    static final WeakHashMap<Object, Integer> map = new WeakHashMap<>();
    static final SoftReference<?>[] cache = new SoftReference<?>[24];
    static final int MB = 1024 * 1024;

    // A subclass can declare a second field with the same name. This one stays strong.
    static class Entry extends WeakReference<Object> {
        Object referent = new byte[8];
        Entry(Object value) { super(value, queue); }
    }

    static void check(boolean ok, String message) {
        if (!ok) throw new AssertionError(message);
    }

    static void populate() {
        for (int i = 0; i < weak.length; i++) {
            Object[] cycle = new Object[1];
            cycle[0] = cycle;
            weak[i] = new Entry(cycle);
        }
        map.put(new Object(), 1);
        map.put(strong, 2);
    }

    static void references() throws Exception {
        WeakReference<Object> keep = new WeakReference<>(strong, queue);
        WeakReference<Object> cleared = new WeakReference<>(new Object(), queue);
        cleared.clear();
        WeakReference<Object> noQueue = new WeakReference<>(new Object());
        PhantomReference<Object> phantom = new PhantomReference<>(new Object(), queue);
        populate();
        System.gc();
        for (int n = 0; n < 100; n++) {
            if (map.size() == 1 && noQueue.get() == null) break;
            Thread.sleep(10);
        }
        check(map.size() == 1 && map.get(strong) == 2, "WeakHashMap cleanup");
        check(noQueue.get() == null && !noQueue.enqueue(), "no queue");
        check(keep.get() == strong && !keep.isEnqueued(), "live target");
        boolean seenPhantom = false;
        for (int i = 0; i <= weak.length; i++) {
            if (i % 200 == 0) System.gc();
            Reference<?> ref = queue.remove(5000);
            check(ref != null && ref.get() == null, "missing reference");
            if (ref == phantom) {
                check(!seenPhantom, "duplicate phantom");
                seenPhantom = true;
            } else {
                check(ref instanceof Entry, "unexpected reference");
                Entry entry = (Entry) ref;
                check(entry.referent instanceof byte[], "lost strong field or duplicate entry");
                entry.referent = null;
            }
        }
        check(seenPhantom && queue.poll() == null, "queue contents");
        for (WeakReference<?> ref : weak) {
            check(ref.get() == null && ((Entry) ref).referent == null, "not cleared or not queued");
        }
        check(cleared.get() == null && !cleared.isEnqueued(), "manual clear");
        System.out.println("weak, phantom, queue and WeakHashMap passed");
    }

    static void fillCache() {
        for (int i = 0; i < cache.length; i++) cache[i] = new SoftReference<>(new byte[MB]);
    }

    static void soft() throws Exception {
        SoftReference<Object> live = new SoftReference<>(strong, queue);
        SoftReference<Object> soft = new SoftReference<>(new byte[MB], queue);
        System.gc();
        check(soft.get() != null && queue.poll() == null, "soft target cleared without pressure");
        fillCache();
        check(soft.get() == null && queue.remove(5000) == soft, "soft target kept under pressure");
        check(live.get() == strong, "live soft target");
        System.out.println("soft references passed");
    }

    static int allocateDirect(int value) {
        ByteBuffer b = ByteBuffer.allocateDirect(MB);
        b.putInt(value);
        return b.getInt(0);
    }

    static void direct() {
        // Force the JDK to request collection without calling System.gc() in this probe.
        ByteBuffer held = ByteBuffer.allocateDirect(MB).putInt(42).duplicate();
        for (int i = 0; i < 64; i++) check(allocateDirect(i) == i, "direct buffer");
        check(held.getInt(0) == 42, "live buffer lost");
        System.out.println("direct buffer cleanup passed");
    }

    public static void main(String[] args) throws Exception {
        if (args[0].equals("direct")) direct();
        else {
            references();
            soft();
        }
    }
}
