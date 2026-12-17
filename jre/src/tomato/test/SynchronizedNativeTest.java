package tomato.test;

public class SynchronizedNativeTest {
    private synchronized native void instance(long n, double x);
    private static synchronized native void shared();

    // 故意不绑定 Native。另一线程持有锁时调用必须阻塞，抛出链接错误后必须释放锁。
    private static int check(boolean isStatic) throws InterruptedException {
        SynchronizedNativeTest target = new SynchronizedNativeTest();
        Object lock = isStatic ? SynchronizedNativeTest.class : target;
        boolean[] released = {false};
        Thread worker = new Thread(() -> {
            try {
                if (isStatic) shared();
                else target.instance(1L, 2.0);
            } catch (UnsatisfiedLinkError expected) {
                released[0] = !Thread.holdsLock(lock);
            }
        });
        boolean blocked;
        synchronized (lock) {
            worker.start();
            while (worker.isAlive() && worker.getState() != Thread.State.BLOCKED) Thread.yield();
            blocked = worker.isAlive();
        }
        worker.join();
        return blocked && released[0] ? Result.SUCCESS : Result.FAILED;
    }

    public static int testInstance() throws InterruptedException { return check(false); }
    public static int testStatic() throws InterruptedException { return check(true); }

    public static int testReentrant() {
        SynchronizedNativeTest target = new SynchronizedNativeTest();
        synchronized (target) {
            try {
                target.instance(1L, 2.0);
                return Result.FAILED;
            } catch (UnsatisfiedLinkError expected) {
                if (!Thread.holdsLock(target)) return Result.FAILED;
            }
        }
        return Thread.holdsLock(target) ? Result.FAILED : Result.SUCCESS;
    }

    public static void main(String[] args) throws InterruptedException {
        if (Result.report("SynchronizedNativeTest", testInstance()) != Result.SUCCESS)
            throw new AssertionError("testInstance");
        if (Result.report("SynchronizedNativeTest", testStatic()) != Result.SUCCESS)
            throw new AssertionError("testStatic");
        if (Result.report("SynchronizedNativeTest", testReentrant()) != Result.SUCCESS)
            throw new AssertionError("testReentrant");
    }
}
