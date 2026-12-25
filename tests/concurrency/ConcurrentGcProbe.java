import java.lang.ref.WeakReference;
import java.util.concurrent.atomic.AtomicReference;

// Transfer cyclic graphs across stacks, static fields, arrays and CAS while GC runs.
public class ConcurrentGcProbe {
    static final AtomicReference<Node> mailbox = new AtomicReference<Node>();
    static volatile Node root;
    static volatile boolean done;
    static volatile int received;

    static class Node implements Cloneable {
        final int tag;
        Node next;
        final byte[] data = new byte[160];
        Node(int tag) {
            this.tag = tag;
            data[159] = (byte) tag;
        }
        Node copy() {
            try { return (Node) super.clone(); }
            catch (CloneNotSupportedException e) { throw new AssertionError(e); }
        }
    }

    static void check(Node n, int tag) {
        if (n.tag != tag || n.data[159] != (byte) tag || n.next.tag != -tag
                || n.next.next.tag != tag || n.next.next.data != n.data) {
            throw new AssertionError("lost graph " + tag);
        }
    }

    static class Reader extends Thread {
        public void run() {
            try {
                Node[] nodes = new Node[3];
                for (int i = 1; i <= 4000; i++) {
                    Node n;
                    while ((n = mailbox.get()) == null) Thread.yield();
                    if (!mailbox.compareAndSet(n, null)) throw new AssertionError("CAS");
                    nodes[0] = n;
                    System.arraycopy(nodes, 0, nodes, 1, 2);
                    nodes[0] = null;
                    root = nodes[1].copy();
                    nodes[1] = null;
                    if ((i & 127) == 0) System.gc();
                    check(root, i);
                    root = null;
                    received = i;
                }
            } finally {
                done = true;
            }
        }
    }

    static class Collector extends Thread {
        int cycles;
        public void run() {
            do {
                System.gc();
                cycles++;
                try { Thread.sleep(1); }
                catch (InterruptedException e) { throw new AssertionError(e); }
            } while (!done);
        }
    }

    // Transfer the only live graph to a new thread while the collector is running.
    static class ShortWorker extends Thread {
        Node argument;
        final int tag;
        boolean checked;

        ShortWorker(int tag) {
            this.tag = tag;
            argument = new Node(tag);
            argument.next = new Node(-tag);
            argument.next.next = argument;
        }

        public void run() {
            Node local = argument;
            argument = null;
            System.gc();
            check(local, tag);
            checked = true;
        }
    }

    static void publish(int i) {
        Node first = new Node(i);
        first.next = new Node(-i);
        first.next.next = first;
        WeakReference<Node> weak = new WeakReference<Node>(first);
        while (!mailbox.compareAndSet(null, first)) {
            if (done) throw new AssertionError("reader stopped");
            Thread.yield();
        }
        Node n = weak.get();
        if (n != null) check(n, i);
    }

    public static void main(String[] args) throws Exception {
        Collector gc = new Collector();
        Reader reader = new Reader();
        gc.setDaemon(true);
        reader.setDaemon(true);
        reader.start();
        gc.start();
        for (int i = 1; i <= 4000; i++) {
            publish(i);
            if (i % 125 == 0) {
                ShortWorker worker = new ShortWorker(i);
                worker.start();
                worker.join();
                if (!worker.checked) throw new AssertionError("worker lost its graph " + i);
            }
        }
        reader.join();
        gc.join();
        if (received != 4000 || gc.cycles == 0) throw new AssertionError("incomplete");
        System.out.println("tomato/test/ConcurrentGcProbe passed");
    }
}
