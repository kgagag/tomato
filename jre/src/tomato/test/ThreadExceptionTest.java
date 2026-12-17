package tomato.test;

public class ThreadExceptionTest {
    public static int test() throws InterruptedException {
        final Thread[] caught = new Thread[1];
        Thread worker = new Thread(new Runnable() {
            public void run() { throw new IllegalArgumentException("worker"); }
        });
        worker.setUncaughtExceptionHandler(new Thread.UncaughtExceptionHandler() {
            public void uncaughtException(Thread t, Throwable error) {
                if (Thread.currentThread() == t && error instanceof IllegalArgumentException
                        && "worker".equals(error.getMessage())) caught[0] = t;
            }
        });
        worker.start();
        worker.join();
        return caught[0] == worker ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) throws InterruptedException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
