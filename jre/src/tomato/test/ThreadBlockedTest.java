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

    public static int testWaitReleasesContendedLock() throws InterruptedException {
        final Object lock = new Object();
        final boolean[] done = {false};
        Thread worker = new Thread(() -> {
            synchronized (lock) {
                done[0] = true;
                lock.notify();
            }
        });
        synchronized (lock) {
            synchronized (lock) {
                worker.start();
                while (worker.getState() != Thread.State.BLOCKED) Thread.yield();
                long deadline = System.nanoTime() + 3_000_000_000L;
                while (!done[0] && System.nanoTime() < deadline) lock.wait(100);
                if (!done[0]) return Result.FAILED;
            }
            if (!Thread.holdsLock(lock)) return Result.FAILED;
        }
        worker.join();
        return Result.SUCCESS;
    }

    public static void main(String[] args) throws InterruptedException {
        Result.check("ThreadBlockedTest", test());
        Result.check("ThreadBlockedTest", testWaitReleasesContendedLock());
    }
}
