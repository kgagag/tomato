package tomato.test;

public class ThreadOwnershipTest {
    public static int test() throws InterruptedException {
        Object lock = new Object();
        try {
            lock.wait(1);
            return Result.FAILED;
        } catch (IllegalMonitorStateException expected) {}
        try {
            lock.notify();
            return Result.FAILED;
        } catch (IllegalMonitorStateException expected) {}
        try {
            Thread.sleep(-1);
            return Result.FAILED;
        } catch (IllegalArgumentException expected) {}
        synchronized (lock) {
            lock.wait(1);
            if (!Thread.holdsLock(lock)) return Result.FAILED;
        }
        return Thread.holdsLock(lock) ? Result.FAILED : Result.SUCCESS;
    }

    public static void main(String[] args) throws InterruptedException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
