// Check the observable order of Java synchronization actions without using sleep for timing.
public class SynchronizationProbe {
    static void check(boolean ok) {
        if (!ok) throw new AssertionError();
    }

    static void await(Thread t, Thread.State state) {
        while (t.getState() != state) {
            check(t.isAlive());
            Thread.yield();
        }
    }

    static class Waiter extends Thread {
        final Object lock;
        int result;

        Waiter(Object lock) { this.lock = lock; setDaemon(true); }
        public void run() {
            synchronized (lock) {
                synchronized (lock) {
                    try {
                        lock.wait();
                        result = isInterrupted() ? 2 : 1;
                    } catch (InterruptedException e) {
                        result = isInterrupted() ? -1 : 3;
                    }
                }
                if (!Thread.holdsLock(lock)) result = -2;
            }
        }
    }

    static void waitOrder() throws Exception {
        Object lock = new Object();
        Waiter first = new Waiter(lock);
        Waiter second = new Waiter(lock);
        first.start();
        second.start();
        await(first, Thread.State.WAITING);
        await(second, Thread.State.WAITING);
        synchronized (lock) {
            first.interrupt();
            await(first, Thread.State.BLOCKED);
            // The waiter cannot clear the flag until it has both holds back.
            check(first.isInterrupted());
            lock.notify();
            await(second, Thread.State.BLOCKED);
            System.gc();
        }
        first.join();
        second.join();
        check(first.result == 3 && second.result == 1);
        System.out.println("tomato/test/InterruptBeforeNotify passed");

        Waiter last = new Waiter(lock);
        last.start();
        await(last, Thread.State.WAITING);
        synchronized (lock) {
            lock.notify();
            await(last, Thread.State.BLOCKED);
            last.interrupt();
        }
        last.join();
        check(last.result == 2);
        System.out.println("tomato/test/NotifyBeforeInterrupt passed");
    }

    static class Worker extends Thread {
        int input, output;
        public void run() { output = input + 1; }
    }

    static void lifetime() throws Exception {
        for (int n = 1; n <= 32; n++) {
            Worker t = new Worker();
            t.input = n;
            t.start();
            if ((n & 1) == 0) t.join();
            else while (t.isAlive()) Thread.yield();
            check(t.output == n + 1);
        }
        System.out.println("tomato/test/StartAndTermination passed");
    }

    static class Listener extends Thread {
        int payload, result;
        public void run() {
            while (!Thread.interrupted()) Thread.yield();
            if (!isInterrupted()) result = payload;
        }
    }

    static void interruptPublication() throws Exception {
        Listener t = new Listener();
        t.start();
        t.payload = 42;
        t.interrupt();
        t.join();
        check(t.result == 42);
        System.out.println("tomato/test/InterruptPublication passed");
    }

    // Two independent writes. Readers cannot disagree about which write came first.
    static final int N = 2048;
    static volatile int round;
    static volatile long x;
    static class Shared { volatile double y; }
    static final Shared shared = new Shared();

    static class Actor extends Thread {
        final int role;
        volatile int done;
        boolean sawOnlyFirst;

        Actor(int role) { this.role = role; }
        public void run() {
            for (int i = 1; i <= N; ++i) {
                while (round != i) Thread.yield();
                if (role == 0) x = 1;
                if (role == 1) shared.y = 1;
                if (role == 2) sawOnlyFirst = x == 1 && shared.y == 0;
                if (role == 3) sawOnlyFirst = shared.y == 1 && x == 0;
                done = i;
            }
        }
    }

    static void independentReads() throws Exception {
        Actor[] actors = new Actor[4];
        for (int i = 0; i < 4; i++) {
            actors[i] = new Actor(i);
            actors[i].start();
        }
        for (int i = 1; i <= N; ++i) {
            x = 0;
            shared.y = 0;
            round = i;
            for (Actor a : actors) while (a.done != i) Thread.yield();
            check(!(actors[2].sawOnlyFirst && actors[3].sawOnlyFirst));
        }
        for (Actor a : actors) a.join();
        System.out.println("tomato/test/IndependentVolatileReads passed");
    }

    public static void main(String[] args) throws Exception {
        waitOrder();
        lifetime();
        interruptPublication();
        independentReads();
    }
}
