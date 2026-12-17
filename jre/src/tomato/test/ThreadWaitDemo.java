package tomato.test;

// 不依赖 Lambda。由两个线程交替追加数字，主线程检查完整顺序。
public class ThreadWaitDemo {
    private final Object lock = new Object();
    private final StringBuilder output = new StringBuilder();
    private int next = 1;

    private Thread worker(final int parity, String name) {
        return new Thread(new Runnable() {
            public void run() {
                synchronized (lock) {
                    while (next <= 10) {
                        while (next <= 10 && next % 2 != parity) {
                            try {
                                lock.wait();
                            } catch (InterruptedException e) {
                                next = 11;
                                lock.notifyAll();
                                return;
                            }
                        }
                        if (next > 10) return;
                        output.append(Thread.currentThread().getName()).append(next++).append(' ');
                        lock.notifyAll();
                    }
                }
            }
        }, name);
    }

    public static void main(String[] args) throws InterruptedException {
        ThreadWaitDemo demo = new ThreadWaitDemo();
        Thread odd = demo.worker(1, "A");
        Thread even = demo.worker(0, "B");
        even.start();
        odd.start();
        odd.join();
        even.join();
        String actual = demo.output.toString().trim();
        System.out.println(actual);
        if (!"A1 B2 A3 B4 A5 B6 A7 B8 A9 B10".equals(actual)) throw new AssertionError();
    }
}
