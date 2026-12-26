import java.lang.ref.PhantomReference;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.WeakReference;

// Do not keep the tested objects in the requesting thread's locals across collections.
public class FinalizationProbe {
    static final Object gate = new Object();
    static final ReferenceQueue<Object> queue = new ReferenceQueue<>();
    static WeakReference<Item> weak;
    static PhantomReference<Item> phantom;
    static volatile Item saved;
    static volatile int calls;
    static volatile boolean entered, release, bad;

    static void check(boolean ok) {
        if (!ok) throw new AssertionError();
    }

    static class Details {
        int number;
        Item back;
    }

    static class Item {
        final Details details;
        long stamp;
        byte[] bytes;

        Item() { this(42); }
        Item(int n) {
            details = new Details();
            details.number = n;
            details.back = this;
            stamp = 0x123456789abcdefL;
            bytes = new byte[1024];
            bytes[1023] = 7;
        }

        boolean valid() {
            return details.number == 42 && details.back == this
                    && stamp == 0x123456789abcdefL && bytes[1023] == 7;
        }

        protected void finalize() throws Exception {
            calls++;
            synchronized (gate) {
                entered = true;
                while (!release) gate.wait();
            }
            if (weak.get() != null || !valid()) bad = true;
            saved = this;
        }
    }

    static void create() {
        Item item = new Item();
        weak = new WeakReference<>(item);
        phantom = new PhantomReference<>(item, queue);
    }

    static void collect() throws Exception {
        System.gc();
        Thread.sleep(5);
    }

    static void checkSaved() {
        Item item = saved;
        check(!bad && calls == 1 && item != null && item.valid());
        check(weak.get() == null && queue.poll() == null);
    }

    static volatile int pairMask;
    static class Node {
        final int id;
        Node peer;
        Node(int id) { this.id = id; }
        protected void finalize() {
            if (peer.peer != this || peer.id != (3 - id) || (pairMask & id) != 0) bad = true;
            pairMask |= id;
        }
    }

    static void createPair() {
        Node left = new Node(1);
        Node right = new Node(2);
        left.peer = right;
        right.peer = left;
    }

    static void resurrect() throws Exception {
        create();
        for (int i = 0; i < 100 && !entered; ++i) collect();
        check(entered && weak.get() == null);
        // Keep the Finalizer busy while two mutually reachable objects await delivery.
        createPair();
        for (int i = 0; i < 3; ++i) collect();
        check(queue.poll() == null && pairMask == 0);
        synchronized (gate) {
            release = true;
            gate.notifyAll();
        }
        for (int i = 0; i < 100 && (saved == null || pairMask != 3); ++i) collect();
        check(!bad && pairMask == 3);
        System.out.println("tomato/test/QueuedFinalizerGraph passed");
        checkSaved();
        collect();
        checkSaved();
        System.out.println("tomato/test/FinalizerPublication passed");
        saved = null;
        for (int i = 0; i < 100; ++i) {
            collect();
            if (queue.poll() == phantom) {
                check(calls == 1);
                System.out.println("tomato/test/ResurrectionAndPhantom passed");
                return;
            }
        }
        throw new AssertionError("phantom after resurrection");
    }

    static final int COUNT = 96;
    static final int[] seen = new int[COUNT];
    static volatile int finished;

    static class Base {
        int n;
        Base(int n) { this.n = n; }
    }
    static class Parent extends Base implements Cloneable {
        int[] values;
        Parent(int n) {
            super(n);
            values = new int[] {n, ~n};
        }
        Parent copy() throws Exception { return (Parent) super.clone(); }
        protected void finalize() {
            synchronized (seen) {
                if (values[0] != n || values[1] != ~n) bad = true;
                seen[n]++;
                finished++;
            }
            if (n == 0) throw new IllegalStateException("ignored by Finalizer");
        }
    }
    static class Child extends Parent {
        Child(int n) { super(n); }
    }

    static void batch() throws Exception {
        for (int i = 0; i < COUNT; ++i) {
            new Base(i);
            Parent p = new Child(i);
            p.copy();
        }
    }

    static void inheritedAndCloned() throws Exception {
        batch();
        for (int i = 0; i < 100 && finished < COUNT * 2; ++i) {
            System.gc();
            System.runFinalization();
            Thread.sleep(5);
        }
        check(!bad && finished == COUNT * 2);
        for (int n : seen) check(n == 2);
        System.out.println("tomato/test/InheritedAndClonedFinalizer passed");
    }

    static volatile int before, after;
    static int fail() { throw new IllegalStateException(); }
    static class Before extends Base {
        Before() { super(fail()); }
        protected void finalize() { before++; }
    }
    static class After extends Base {
        After() { super(42); fail(); }
        protected void finalize() { after = n; }
    }

    static void failed() {
        try { new Before(); } catch (IllegalStateException expected) {}
        try { new After(); } catch (IllegalStateException expected) {}
    }

    public static void main(String[] args) throws Exception {
        resurrect();
        inheritedAndCloned();
        failed();
        for (int i = 0; i < 100 && after == 0; ++i) collect();
        collect();
        System.runFinalization();
        check(before == 0 && after == 42 && calls == 1 && finished == COUNT * 2);
        System.out.println("tomato/test/FinalizerEligibility passed");
    }
}
