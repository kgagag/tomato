package tomato.test;

import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ScheduledThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.locks.LockSupport;
import java.util.concurrent.locks.ReentrantLock;

public class ThreadParkTest {
    private static boolean awaitState(Thread worker, Thread.State state) {
        long start = System.nanoTime();
        while (worker.isAlive() && System.nanoTime() - start < 5_000_000_000L) {
            if (worker.getState() == state) return true;
            Thread.yield();
        }
        return false;
    }

    public static int testPermit() throws InterruptedException {
        Object blocker = new Object();
        Thread worker = new Thread(() -> {
            // 连续给两次许可，第一次 park 消耗一张，第二次仍要等待。
            LockSupport.unpark(Thread.currentThread());
            LockSupport.unpark(Thread.currentThread());
            LockSupport.parkNanos(TimeUnit.SECONDS.toNanos(30));
            LockSupport.park(blocker);
        });
        worker.setDaemon(true);
        worker.start();
        boolean waiting = awaitState(worker, Thread.State.WAITING)
                && LockSupport.getBlocker(worker) == blocker;
        LockSupport.unpark(worker);
        worker.join(5000);
        if (worker.isAlive()) {
            worker.interrupt();
            return Result.FAILED;
        }
        return waiting && LockSupport.getBlocker(worker) == null
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testInterrupt() throws InterruptedException {
        boolean[] ok = {false};
        Thread worker = new Thread(() -> {
            LockSupport.parkUntil(System.currentTimeMillis() + 30000);
            // 带着中断标志再次 park 应立即返回，标志由 interrupted() 清除。
            LockSupport.park();
            ok[0] = Thread.currentThread().isInterrupted() && Thread.interrupted()
                    && !Thread.interrupted();
        });
        worker.setDaemon(true);
        worker.start();
        boolean waiting = awaitState(worker, Thread.State.TIMED_WAITING);
        worker.interrupt();
        worker.join(5000);
        return waiting && !worker.isAlive() && ok[0] ? Result.SUCCESS : Result.FAILED;
    }

    public static int testTimeout() throws InterruptedException {
        // 主线程之前做过中断测试，可能仍有可用许可。新线程从无许可状态开始。
        boolean[] ok = {false};
        Thread worker = new Thread(() -> {
            long start = System.nanoTime();
            LockSupport.parkNanos(5_000_000);
            if (System.nanoTime() - start < 5_000_000) return;
            long deadline = System.currentTimeMillis() + 5;
            LockSupport.parkUntil(deadline);
            ok[0] = System.currentTimeMillis() >= deadline;
        });
        worker.setDaemon(true);
        worker.start();
        worker.join(5000);
        return !worker.isAlive() && ok[0] ? Result.SUCCESS : Result.FAILED;
    }

    public static int testLock() throws InterruptedException {
        ReentrantLock lock = new ReentrantLock();
        CountDownLatch done = new CountDownLatch(1);
        Thread worker = new Thread(() -> {
            lock.lock();
            try {
                done.countDown();
            } finally {
                lock.unlock();
            }
        });
        worker.setDaemon(true);
        lock.lock();
        boolean queued;
        try {
            worker.start();
            queued = awaitState(worker, Thread.State.WAITING) && lock.hasQueuedThread(worker);
        } finally {
            lock.unlock();
        }
        boolean released = done.await(5, TimeUnit.SECONDS);
        worker.join(5000);
        return queued && released && !worker.isAlive() ? Result.SUCCESS : Result.FAILED;
    }

    public static int testExecutor() throws InterruptedException {
        ScheduledThreadPoolExecutor pool = new ScheduledThreadPoolExecutor(1);
        CountDownLatch done = new CountDownLatch(2);
        try {
            pool.execute(done::countDown);
            pool.schedule(done::countDown, 10, TimeUnit.MILLISECONDS);
            if (!done.await(5, TimeUnit.SECONDS)) return Result.FAILED;
        } finally {
            pool.shutdownNow();
        }
        return pool.awaitTermination(5, TimeUnit.SECONDS) ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) throws InterruptedException {
        Result.check("ThreadParkTest", testPermit(), "testPermit");
        Result.check("ThreadParkTest", testInterrupt(), "testInterrupt");
        Result.check("ThreadParkTest", testTimeout(), "testTimeout");
        Result.check("ThreadParkTest", testLock(), "testLock");
        Result.check("ThreadParkTest", testExecutor(), "testExecutor");
    }
}
