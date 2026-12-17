package tomato.test;

public class ThreadWaitInterruptTest {
    public static int test() throws InterruptedException {
        final Object lock = new Object();
        final boolean[] ok = {false};
        Thread worker = new Thread(new Runnable() {
            public void run() {
                synchronized (lock) {
                    synchronized (lock) {
                        try {
                            for (;;) lock.wait();
                        } catch (InterruptedException expected) {
                            ok[0] = Thread.holdsLock(lock) && !Thread.interrupted();
                        }
                    }
                    ok[0] &= Thread.holdsLock(lock);
                }
            }
        });
        worker.start();
        while (worker.isAlive() && worker.getState() != Thread.State.WAITING) Thread.yield();
        synchronized (lock) {
            worker.interrupt();
        }
        worker.join();
        return ok[0] ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) throws InterruptedException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
