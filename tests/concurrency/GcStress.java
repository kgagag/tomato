import java.util.concurrent.atomic.AtomicReference;

// Eight writers publish cyclic graphs. Each also checks another writer's most recent graph.
public class GcStress {
    static final Worker[] workers = new Worker[8];
    static volatile boolean stop;

    static class Node {
        final int owner, sequence;
        final byte[] bytes;
        Node next;

        Node(int owner, int sequence, int size) {
            this.owner = owner;
            this.sequence = sequence;
            bytes = new byte[size];
            bytes[0] = (byte) owner;
            bytes[size - 1] = (byte) sequence;
        }

        void check(int expectedOwner, int expectedSequence) {
            if (owner != expectedOwner || sequence != expectedSequence
                    || bytes[0] != (byte) owner || bytes[bytes.length - 1] != (byte) sequence
                    || next.next != this || next.owner != owner || next.sequence != ~sequence
                    || next.bytes[0] != (byte) owner || next.bytes[30] != (byte) ~sequence) {
                throw new AssertionError("corrupt graph " + expectedOwner + "/" + expectedSequence);
            }
        }
    }

    static class Worker extends Thread {
        final int id;
        final AtomicReference<Node> latest = new AtomicReference<>();
        final Node[] history = new Node[64];
        volatile int progress;

        Worker(int id) { this.id = id; }

        void step(int i) {
            int size = (i & 63) == 0 ? 16384 : 128 + ((i * 37) & 1023);
            Node node = new Node(id, i, size);
            node.next = new Node(id, ~i, 31);
            node.next.next = node;
            int slot = i & 63;
            if (i > 64) history[slot].check(id, i - 64);
            history[slot] = node;
            if (!latest.compareAndSet(i == 1 ? null : history[(i - 1) & 63], node)) {
                throw new AssertionError("lost publication " + id + "/" + i);
            }
            Node other = workers[(id + 1) % workers.length].latest.get();
            if (other != null) other.check((id + 1) % workers.length, other.sequence);
        }

        public void run() {
            int i = 0;
            while (!stop) {
                step(++i);
                if ((i & 63) == 0) progress = i;
            }
            progress = i;
        }

        void verify() {
            latest.get().check(id, progress);
            for (int i = progress; i > progress - 64; i--) history[i & 63].check(id, i);
        }
    }

    public static void main(String[] args) throws Exception {
        long duration = Long.parseLong(args[0]) * 1_000_000_000L;
        Runtime rt = Runtime.getRuntime();
        for (int i = 0; i < workers.length; i++) workers[i] = new Worker(i);
        for (Worker w : workers) w.start();
        long start = System.nanoTime();
        do {
            Thread.sleep(2000);
            StringBuilder line = new StringBuilder("progress");
            line.append(' ').append((System.nanoTime() - start) / 1_000_000);
            line.append(' ').append(rt.totalMemory() - rt.freeMemory());
            for (Worker w : workers) {
                if (!w.isAlive()) throw new AssertionError("worker exited " + w.id);
                line.append(' ').append(w.progress);
            }
            System.out.println(line);
        } while (System.nanoTime() - start < duration);
        stop = true;
        for (Worker w : workers) w.join();
        System.gc();
        System.gc();
        long total = 0;
        for (Worker w : workers) {
            w.verify();
            total += w.progress;
        }
        System.out.println("graphs " + total + " retainedBytes " + (rt.totalMemory() - rt.freeMemory()));
        System.out.println("tomato/test/GcStress passed");
    }
}
