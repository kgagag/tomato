package tomato.test;

public class ThreadMonitorTest {
    private static int count;

    private static synchronized void increment() {
        if (!Thread.holdsLock(ThreadMonitorTest.class)) throw new AssertionError();
        int old = count;
        Thread.yield();
        count = old + 1;
    }

    private synchronized void fail() {
        synchronized (this) {
            throw new IllegalStateException();
        }
    }

    public static int test() throws InterruptedException {
        count = 0;
        ThreadMonitorTest object = new ThreadMonitorTest();
        try {
            object.fail();
            return Result.FAILED;
        } catch (IllegalStateException expected) {
            if (Thread.holdsLock(object)) return Result.FAILED;
        }
        Runnable work = new Runnable() {
            public void run() {
                for (int i = 0; i < 100; i++) increment();
            }
        };
        Thread a = new Thread(work);
        Thread b = new Thread(work);
        a.start();
        b.start();
        a.join();
        b.join();
        return count == 200 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) throws InterruptedException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
