package tomato.test;

public class ThreadLocalDemo {
    private static final ThreadLocal<String> local = new ThreadLocal<>();

    private static class Worker implements Runnable {
        String value;

        public void run() {
            if (local.get() != null) return;
            local.set(Thread.currentThread().getName());
            value = local.get();
            local.remove();
            if (local.get() != null) value = null;
        }
    }

    public static void main(String[] args) throws InterruptedException {
        local.set("main");
        Worker first = new Worker();
        Worker second = new Worker();
        Thread a = new Thread(first, "A");
        Thread b = new Thread(second, "B");
        a.start();
        b.start();
        a.join();
        b.join();
        System.out.println("ThreadLocal=" + local.get() + "/" + first.value + "/" + second.value);
        if (!"main".equals(local.get()) || !"A".equals(first.value)
                || !"B".equals(second.value)) throw new AssertionError();
        local.remove();
    }
}
