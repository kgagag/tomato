import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;

public class ConcurrentProbe {
    private static final Object gate = new Object();
    private static boolean entered, release;
    private static int initializations;
    private static final AtomicInteger count = new AtomicInteger();
    private static final AtomicLong total = new AtomicLong();
    private static final AtomicReference<Object> winner = new AtomicReference<Object>();
    private static volatile int published;
    private static int payload;
    private static final byte[] narrow = new byte[8];
    private static final int[] adjacent = new int[8];
    private static final Object[] references = new Object[8];

    private static void require(boolean condition) {
        if (!condition) throw new AssertionError();
    }

    static class Slow {
        static final int value = init();
        static int init() {
            int[] local = {42};
            synchronized (gate) {
                initializations++;
                entered = true;
                gate.notifyAll();
                while (!release) {
                    try { gate.wait(); }
                    catch (InterruptedException e) { throw new AssertionError(e); }
                }
            }
            return local[0];
        }
    }

    static class Reader extends Thread {
        int result;
        public void run() { result = Slow.value; }
    }

    static boolean contains(StackTraceElement[] trace, Class<?> type, String method) {
        if (trace == null) return false;
        for (StackTraceElement frame : trace) {
            if (frame.getClassName().equals(type.getName()) && frame.getMethodName().equals(method))
                return true;
        }
        return false;
    }

    static class Broken {
        static final int value = fail();
        static int fail() { throw new RuntimeException(); }
    }

    static class FailureReader extends Thread {
        int result;
        public void run() {
            try { result = Broken.value; }
            catch (ExceptionInInitializerError expected) { result = 1; }
            catch (NoClassDefFoundError expected) { result = 2; }
        }
    }

    static void initialization() throws Exception {
        Reader first = new Reader(), second = new Reader();
        first.start();
        synchronized (gate) {
            while (!entered) gate.wait();
        }
        second.start();
        // Unrelated allocation, monitor acquisition and GC must all make progress.
        int[] other = new int[10];
        other[0] = 13;
        System.gc();
        try {
            StackTraceElement[] trace = first.getStackTrace();
            require(contains(trace, Slow.class, "init") && contains(trace, Reader.class, "run"));
            java.util.Map<Thread, StackTraceElement[]> all = Thread.getAllStackTraces();
            require(contains(all.get(first), Slow.class, "init"));
            require(contains(all.get(Thread.currentThread()), ConcurrentProbe.class, "initialization"));
        } finally {
            synchronized (gate) {
                release = true;
                gate.notifyAll();
            }
        }
        first.join();
        second.join();
        require(first.getStackTrace().length == 0);
        System.out.println("tomato/test/ConcurrentThreadTrace passed");
        require(first.result == 42 && second.result == 42 && initializations == 1 && other[0] == 13);
        FailureReader a = new FailureReader(), b = new FailureReader();
        a.start();
        b.start();
        a.join();
        b.join();
        require(a.result * b.result == 2);
        System.out.println("tomato/test/ConcurrentInitialization passed");
        Thread sender = new Thread() {
            public void run() {
                payload = 567;
                published = 1;
                while (published == 1) Thread.yield();
            }
        };
        sender.start();
        while (published == 0) Thread.yield();
        require(payload == 567);
        published = 2;
        sender.join();
        System.out.println("tomato/test/ConcurrentPublication passed");
    }

    static class Pair { int a, b; }
    static final Pair pair = new Pair();

    static class Worker extends Thread {
        final int index;
        boolean ok;
        Worker(int id) { index = id; }
        // A compiled helper updates adjacent slots while the outer loop exercises native CAS.
        static void publish(int[] slots, Object[] refs, byte[] packed, int index, int[] data) {
            packed[index]++;
            refs[index] = data;
            slots[index] += data[0];
        }

        public void run() {
            int[] keep = {index, 123};
            for (int i = 1; i <= 3000; ++i) {
                int[] data = new int[64];
                data[0] = i;
                publish(adjacent, references, narrow, index, data);
                if (index == 0) pair.a++;
                if (index == 1) pair.b++;
                count.incrementAndGet();
                total.addAndGet(i);
                winner.compareAndSet(null, this);
                if ((i & 1023) == 0) System.gc();
                require(((int[])references[index])[0] == i && keep[0] == index && keep[1] == 123);
            }
            ok = true;
        }
    }

    static void stress(int n) throws Exception {
        Worker[] all = new Worker[n];
        for (int i = 0; i < n; ++i) all[i] = new Worker(i);
        for (Worker w : all) w.start();
        for (Worker w : all) w.join();
        int expected = 3000 * 3001 / 2;
        for (Worker w : all) require(w.ok && adjacent[w.index] == expected && narrow[w.index] == (byte)3000);
        require(pair.a == 3000 && (n == 1 || pair.b == 3000));
        require(count.get() == n * 3000 && total.get() == n * (long)expected);
        require(winner.get() instanceof Worker);
        System.out.println("tomato/test/ConcurrentHeap passed");
    }

    static class Counter extends Thread {
        int value;
        final int[] array = new int[16];
        void update(int n) {
            for (int i = 0; i < n; i++) {
                value++;
                array[i & 15]++;
            }
        }
        public void run() {
            update(32000);
            synchronized (gate) {
                ready++;
                gate.notifyAll();
                while (!release) {
                    try { gate.wait(); }
                    catch (InterruptedException e) { throw new AssertionError(e); }
                }
            }
            update(1600000);
        }
    }

    static int ready;
    static void benchmark(int n) throws Exception {
        Counter[] counters = new Counter[n];
        for (int i = 0; i < n; i++) {
            counters[i] = new Counter();
            counters[i].start();
        }
        long start;
        synchronized (gate) {
            while (ready < n) gate.wait();
            start = System.nanoTime();
            release = true;
            gate.notifyAll();
        }
        for (Counter c : counters) c.join();
        long elapsed = System.nanoTime() - start;
        for (Counter c : counters) {
            require(c.value == 1632000);
            for (int value : c.array) require(value == 102000);
        }
        System.out.println(elapsed);
    }

    public static void main(String[] args) throws Exception {
        int n = Integer.parseInt(args[0]);
        if (args.length > 1) benchmark(n);
        else {
            initialization();
            stress(n);
        }
    }
}
