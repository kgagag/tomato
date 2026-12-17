package tomato.test;

public class FullGcThreadTest implements Runnable {
    private boolean ready;
    private boolean resume;
    private boolean valid;

    public synchronized void run() {
        // The only reference to this array is in the waiting thread's stack.
        int[] local = {17, 42};
        ready = true;
        notifyAll();
        try {
            while (!resume) wait();
            valid = local[0] == 17 && local[1] == 42 && Thread.holdsLock(this);
        } catch (InterruptedException unexpected) {
            throw new AssertionError(unexpected);
        }
    }

    public static int test() throws InterruptedException {
        FullGcThreadTest gate = new FullGcThreadTest();
        Thread thread = new Thread(gate);
        thread.start();
        synchronized (gate) {
            while (!gate.ready) gate.wait();
            try {
                FullGcTest.churn();
            } finally {
                gate.resume = true;
                gate.notifyAll();
            }
        }
        thread.join();
        return gate.valid ? Result.SUCCESS : Result.FAILED;
    }

    private static class Allocator extends Thread {
        int sum;

        public void run() {
            int[] local = new int[1];
            for (int i = 1; i <= 1100; i++) {
                int[] block = new int[512];
                block[511] = i;
                local[0] += block[511];
            }
            sum = local[0];
        }
    }

    public static int testConcurrent() throws InterruptedException {
        Allocator first = new Allocator();
        Allocator second = new Allocator();
        first.start();
        second.start();
        first.join();
        second.join();
        int expected = 1100 * 1101 / 2;
        return first.sum == expected && second.sum == expected ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) throws InterruptedException {
        if (Result.report("FullGcThreadTest", test()) != Result.SUCCESS)
            throw new AssertionError("test");
        if (Result.report("FullGcThreadTest", testConcurrent()) != Result.SUCCESS)
            throw new AssertionError("testConcurrent");
    }
}
