package tomato.test;

public class ThreadBlockedTest {
    public static int test() throws InterruptedException {
        final Object lock = new Object();
        final boolean[] entered = {false};
        Thread worker = new Thread(new Runnable() {
            public void run() {
                synchronized (lock) {
                    entered[0] = Thread.holdsLock(lock) && Thread.interrupted();
                }
            }
        });
        synchronized (lock) {
            worker.start();
            while (worker.isAlive() && worker.getState() != Thread.State.BLOCKED) Thread.yield();
            worker.interrupt();
            Thread.sleep(1);
            if (entered[0] || !Thread.holdsLock(lock)) return Result.FAILED;
        }
        worker.join();
        return entered[0] ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) throws InterruptedException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
