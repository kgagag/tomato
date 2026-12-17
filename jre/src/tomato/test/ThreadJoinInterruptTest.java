package tomato.test;

public class ThreadJoinInterruptTest {
    public static int test() throws InterruptedException {
        final Thread owner = Thread.currentThread();
        final boolean[] caught = {false};
        Thread worker = new Thread(new Runnable() {
            public void run() {
                try {
                    owner.join();
                } catch (InterruptedException expected) {
                    caught[0] = !Thread.interrupted() && !Thread.holdsLock(owner);
                }
            }
        });
        worker.start();
        while (worker.isAlive() && worker.getState() != Thread.State.WAITING) Thread.yield();
        worker.interrupt();
        worker.join();
        Thread.currentThread().interrupt();
        try {
            Thread.sleep(0);
            return Result.FAILED;
        } catch (InterruptedException expected) {
            return caught[0] && !Thread.interrupted() ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static void main(String[] args) throws InterruptedException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
