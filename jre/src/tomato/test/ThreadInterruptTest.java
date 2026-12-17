package tomato.test;

public class ThreadInterruptTest {
    public static int test() throws InterruptedException {
        final boolean[] ok = {false};
        Thread sleeper = new Thread(new Runnable() {
            public void run() {
                try {
                    Thread.sleep(10000);
                } catch (InterruptedException expected) {
                    ok[0] = !Thread.currentThread().isInterrupted();
                }
            }
        });
        sleeper.start();
        while (sleeper.isAlive() && sleeper.getState() != Thread.State.TIMED_WAITING) Thread.yield();
        sleeper.join(2);
        boolean timedOut = sleeper.isAlive();
        sleeper.interrupt();
        sleeper.join();
        Thread.currentThread().interrupt();
        boolean set = Thread.currentThread().isInterrupted();
        boolean consumed = Thread.interrupted();
        return ok[0] && timedOut && set && consumed && !Thread.interrupted()
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) throws InterruptedException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
