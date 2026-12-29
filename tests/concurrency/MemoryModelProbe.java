// Every check describes a forbidden result, independent of which thread runs first.
public class MemoryModelProbe {
    static final int ROUNDS = 4096;

    static void check(boolean ok) {
        if (!ok) throw new AssertionError();
    }

    static class Mailbox {
        int payload;
        long checksum;
        float ratio;
        double balance;
        volatile long sequence;
        volatile int ack;

        void publish(int n) {
            payload = n;
            checksum = ~(long) n;
            ratio = -n * 0.25f;
            balance = n + 0.125;
            sequence = ((long) n << 32) | n;
        }

        boolean receive(int n) {
            if (sequence != (((long) n << 32) | n)) return false;
            check(payload == n && checksum == ~(long) n);
            check(ratio == -n * 0.25f && balance == n + 0.125);
            ack = n;
            return true;
        }
    }

    static void publication() throws Exception {
        final Mailbox box = new Mailbox();
        Thread writer = new Thread() {
            public void run() {
                for (int n = 1; n <= ROUNDS; n++) {
                    while (box.ack != n - 1) Thread.yield();
                    box.publish(n);
                }
            }
        };
        writer.start();
        for (int n = 1; n <= ROUNDS; n++) {
            while (!box.receive(n)) Thread.yield();
            if (n == ROUNDS / 2) System.gc();
        }
        writer.join();
        check(box.ack == ROUNDS);
        System.out.println("tomato/test/VolatilePublication passed");
    }

    static volatile boolean copied;

    // Publish one complete copy, then wait until the reader has copied it back out.
    static void arrayCopyPublication() throws Exception {
        final int size = 1027, rounds = 256;
        final int[] shared = new int[size + 2];
        Thread writer = new Thread() {
            public void run() {
                int[] src = new int[size];
                for (int n = 1; n <= rounds; n++) {
                    for (int i = 0; i < size; i++) src[i] = n * 2048 + i;
                    while (copied) Thread.yield();
                    System.arraycopy(src, 0, shared, 1, size);
                    copied = true;
                }
            }
        };
        writer.start();
        int[] dst = new int[size];
        for (int n = 1; n <= rounds; n++) {
            while (!copied) Thread.yield();
            if (n == rounds / 2) System.gc();
            System.arraycopy(shared, 1, dst, 0, size);
            copied = false;
            for (int i = 0; i < size; i++) check(dst[i] == n * 2048 + i);
        }
        writer.join();
        check(shared[0] == 0 && shared[size + 1] == 0);
        System.out.println("tomato/test/ArrayCopyPublication passed");
    }

    static class Cell {
        volatile int x, y;
        int left, right;

        void left() { x = 1; left = y; }
        void right() { y = 1; right = x; }
    }

    // Each worker writes its own volatile before reading its peer's volatile.
    // Both reads cannot return zero in a single synchronization order.
    static void storeBuffering() throws Exception {
        final Cell[] cells = new Cell[ROUNDS];
        for (int i = 0; i < ROUNDS; i++) cells[i] = new Cell();
        Thread other = new Thread() {
            public void run() {
                for (int i = 0; i < ROUNDS; i++) {
                    while (current != cells[i]) Thread.yield();
                    cells[i].left();
                    done = i + 1;
                }
            }
        };
        other.start();
        for (int i = 0; i < ROUNDS; i++) {
            signal(cells[i]);
            cells[i].right();
            while (done != i + 1) Thread.yield();
            check(cells[i].left == 1 || cells[i].right == 1);
        }
        other.join();
        System.out.println("tomato/test/VolatileStoreBuffering passed");
    }

    static volatile Cell current;
    static volatile int done;

    static void signal(Cell cell) { current = cell; }

    // The flag belongs to the parent. The child hides it with a plain field.
    static class Parent {
        volatile int version;
    }

    static class Message extends Parent {
        int version;
        long value;
        volatile int ack;

        void send(int n) {
            version = -n;
            value = ((long) n << 32) | n;
            super.version = n;
        }
    }

    static void inheritedVolatile() throws Exception {
        final Message message = new Message();
        Parent parent = message;
        Thread writer = new Thread() {
            public void run() {
                for (int n = 1; n <= ROUNDS; n++) {
                    while (message.ack != n - 1) Thread.yield();
                    message.send(n);
                }
            }
        };
        writer.start();
        for (int n = 1; n <= ROUNDS; n++) {
            while (parent.version != n) Thread.yield();
            check(message.version == -n && message.value == (((long) n << 32) | n));
            message.ack = n;
        }
        writer.join();
        System.out.println("tomato/test/InheritedVolatile passed");
    }

    // The inner loop may reuse the array and bias, but a new publication replaces both.
    static class Batch {
        int[] values;
        int bias;
        volatile int ready, ack;

        int sum() {
            int s = 0;
            for (int i = 0; i < values.length; i++) s += values[i] + bias;
            return s;
        }
    }

    static void publishedLoop() throws Exception {
        final Batch batch = new Batch();
        Thread writer = new Thread() {
            public void run() {
                for (int n = 1; n <= 128; n++) {
                    while (batch.ack != n - 1) Thread.yield();
                    batch.values = new int[256 + (n & 1)];
                    batch.values[0] = n;
                    batch.bias = n;
                    batch.ready = n;
                }
            }
        };
        writer.start();
        int total = 0, expected = 0;
        for (int n = 1; n <= 128; n++) {
            while (batch.ready != n) Thread.yield();
            total += batch.sum();
            batch.ack = n;
            expected += n * (257 + (n & 1));
        }
        writer.join();
        check(total == expected);
        System.out.println("tomato/test/PublishedLoop passed");
    }

    static class Snapshot {
        final int number;
        final long inverse;
        final int[] data;
        final Details details;

        static class Details {
            int number;
            long inverse;
        }

        Snapshot(int n) {
            number = n;
            inverse = ~(long) n;
            data = new int[] {n, n + 1};
            details = new Details();
            details.number = n;
            details.inverse = inverse;
        }

        boolean valid() {
            return number > 0 && inverse == ~(long) number
                    && data != null && data[0] == number && data[1] == number + 1
                    && details != null && details.number == number && details.inverse == inverse;
        }
    }

    static class Holder {
        Snapshot current = new Snapshot(1); // Deliberately plain, not volatile.
        volatile boolean ready;

        void publish(int n) { current = new Snapshot(n); }
        boolean valid() { return current.valid(); }
    }

    static void finalFields() throws Exception {
        final Holder holder = new Holder();
        Thread writer = new Thread() {
            public void run() {
                while (!holder.ready) Thread.yield();
                for (int i = 2; i <= ROUNDS; i++) holder.publish(i);
            }
        };
        writer.start();
        holder.ready = true;
        // A stale reference is legal. A partially constructed final field is not.
        for (int i = 0; i < ROUNDS * 4; i++) check(holder.valid());
        writer.join();
        check(holder.current.number == ROUNDS && holder.valid());
        System.out.println("tomato/test/FinalPublication passed");
    }

    static class Counter {
        int value, inverse = -1;
        static int total;

        synchronized void increment() {
            check(inverse == ~value);
            inverse = ~++value;
        }

        static synchronized void incrementStatic() { total++; }

        synchronized void fail() {
            increment();  // Reentrant acquisition, then exceptional return.
            throw new IllegalStateException();
        }
    }

    static void monitors() throws Exception {
        final Counter counter = new Counter();
        for (int i = 0; i < 64; ++i) {
            try { counter.fail(); throw new AssertionError(); }
            catch (IllegalStateException expected) {}
        }
        Thread writer = new Thread() {
            public void run() {
                for (int i = 0; i < ROUNDS; i++) {
                    counter.increment();
                    Counter.incrementStatic();
                }
            }
        };
        writer.start();
        for (int i = 0; i < ROUNDS; i++) {
            synchronized (counter) {
                check(counter.inverse == ~counter.value);
                counter.inverse = ~++counter.value;
            }
            synchronized (Counter.class) { Counter.total++; }
        }
        writer.join();
        check(counter.value == 2 * ROUNDS + 64 && counter.inverse == ~counter.value);
        check(Counter.total == 2 * ROUNDS);
        System.out.println("tomato/test/MonitorPublication passed");
    }

    public static void main(String[] args) throws Exception {
        publication();
        arrayCopyPublication();
        inheritedVolatile();
        publishedLoop();
        storeBuffering();
        finalFields();
        monitors();
    }
}
