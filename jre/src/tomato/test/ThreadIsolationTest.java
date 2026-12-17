package tomato.test;

public class ThreadIsolationTest {
    public static int test() throws InterruptedException {
        final ThreadLocal<String> local = new ThreadLocal<>();
        local.set("main");
        final boolean[] ok = {false};
        Thread worker = new Thread(new Runnable() {
            public void run() {
                if (local.get() != null) return;
                local.set("worker");
                ok[0] = "worker".equals(local.get()) && Thread.currentThread().isDaemon();
            }
        });
        worker.setDaemon(true);
        worker.start();
        worker.join();
        return ok[0] && "main".equals(local.get()) ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) throws InterruptedException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
