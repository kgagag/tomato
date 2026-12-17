package tomato.test;

public class ThreadNotifyTest {
    private static class Gate implements Runnable {
        int permits;
        int completed;
        public synchronized void run() {
            try {
                while (permits == 0) wait();
                permits--;
                completed++;
            } catch (InterruptedException unexpected) {
                throw new AssertionError(unexpected);
            }
        }
    }

    public static int test() throws InterruptedException {
        Gate gate = new Gate();
        Thread a = new Thread(gate);
        Thread b = new Thread(gate);
        a.start();
        b.start();
        while (a.getState() != Thread.State.WAITING || b.getState() != Thread.State.WAITING) {
            Thread.yield();
        }
        synchronized (gate) {
            gate.permits = 1;
            gate.notify();
        }
        while (a.isAlive() && b.isAlive()) Thread.yield();
        synchronized (gate) {
            gate.permits = 1;
            gate.notifyAll();
        }
        a.join();
        b.join();
        return gate.completed == 2 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) throws InterruptedException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
