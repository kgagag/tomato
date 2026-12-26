import java.io.ByteArrayInputStream;
import java.io.InputStream;
import java.io.PrintStream;
import java.lang.reflect.Field;
import java.util.concurrent.atomic.AtomicReference;

public class PublicationProbe {
    static final int N = 2048;
    static void check(boolean ok) {
        if (!ok) throw new AssertionError();
    }

    static class Failure extends RuntimeException {
        Snapshot snapshot;
    }

    static class Snapshot {
        final int number;
        final int[] data;
        Snapshot(int n) {
            number = n;
            data = new int[1];
            data[0] = ~n;
        }
        Snapshot(int n, Failure failure) {
            number = n;
            data = new int[1];
            failure.snapshot = this;
            data[0] = ~n;
            throw failure;
        }
        boolean valid() { return number > 0 && data != null && data[0] == ~number; }
    }

    static class Holder {
        Snapshot latest = new Snapshot(1);
        volatile boolean ready;
        void publish(int n) { latest = new Snapshot(n); }
    }

    static void constructors() throws Exception {
        final Holder h = new Holder();
        Thread t = new Thread() {
            public void run() {
                Failure failure = new Failure();
                while (!h.ready) Thread.yield();
                for (int i = 2; i <= N; i++) {
                    if ((i & 1) == 0) {
                        try { new Snapshot(i, failure); }
                        catch (Failure e) { h.latest = e.snapshot; }
                    } else h.publish(i);
                }
            }
        };
        t.start();
        h.ready = true;
        for (int i = 0; i < N * 8; i++) check(h.latest.valid());
        t.join();
        check(h.latest.number == N && h.latest.valid());
        System.out.println("tomato/test/AbruptConstructorFreeze passed");
    }

    static class Box {
        final int id;
        final int[] contents;
        Box() { id = 0; contents = null; }
        boolean valid() { return id == 42 && contents[0] == 43; }
    }

    static class Reader extends Thread {
        Box plain;
        volatile boolean ready, done;
        boolean valid;
        public void run() {
            ready = true;
            while (!done) {
                Box value = plain;
                if (value != null && !value.valid()) return;
            }
            valid = plain.valid();
        }
    }

    static void reflectedFinal() throws Exception {
        Field id = Box.class.getDeclaredField("id");
        Field contents = Box.class.getDeclaredField("contents");
        id.setAccessible(true);
        contents.setAccessible(true);
        Reader reader = new Reader();
        reader.setDaemon(true);
        reader.start();
        while (!reader.ready) Thread.yield();
        for (int i = 0; i < N; ++i) {
            Box b = new Box();
            id.setInt(b, 42);
            contents.set(b, new int[] {43});
            reader.plain = b;
        }
        reader.done = true;
        reader.join();
        check(reader.valid && reader.plain.valid());
        System.out.println("tomato/test/ReflectiveFinalUpdate passed");
    }

    static class Message {
        int payload;
        long check;
    }

    static void atomics() throws Exception {
        final AtomicReference<Message> slot = new AtomicReference<>();
        Thread writer = new Thread() {
            public void run() {
                for (int i = 1; i <= N; ++i) {
                    while (slot.get() != null) Thread.yield();
                    Message m = new Message();
                    m.payload = i;
                    m.check = ~(long) i;
                    if ((i & 1) == 0) slot.lazySet(m);
                    else check(slot.compareAndSet(null, m));
                }
            }
        };
        writer.start();
        for (int i = 1; i <= N; ++i) {
            Message m;
            while ((m = slot.get()) == null) Thread.yield();
            check(m.payload == i && m.check == ~(long) i);
            check(!slot.compareAndSet(null, null));
            check(slot.compareAndSet(m, null));
            if (i == N / 2) System.gc();
        }
        writer.join();
        System.out.println("tomato/test/OrderedAndCasPublication passed");
    }

    static boolean streams(InputStream in, PrintStream out, PrintStream err) {
        return System.in == in && System.out == out && System.err == err;
    }

    static void mutableSystemFields() {
        InputStream in = System.in;
        PrintStream out = System.out, err = System.err;
        InputStream other = new ByteArrayInputStream(new byte[0]);
        try {
            for (int i = 0; i < 128; ++i) {
                boolean swap = (i & 1) == 0;
                System.setIn(swap ? other : in);
                System.setOut(swap ? err : out);
                System.setErr(swap ? out : err);
                check(streams(swap ? other : in, swap ? err : out, swap ? out : err));
            }
        } finally {
            System.setIn(in);
            System.setOut(out);
            System.setErr(err);
        }
        System.out.println("tomato/test/WriteProtectedSystemFields passed");
    }

    public static void main(String[] args) throws Exception {
        constructors();
        reflectedFinal();
        atomics();
        mutableSystemFields();
    }
}
