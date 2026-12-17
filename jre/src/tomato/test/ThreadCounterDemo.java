package tomato.test;

// 两个线程共享同一个 Runnable，竞争同一把实例锁。
public class ThreadCounterDemo implements Runnable {
    private int count;

    private synchronized void increment() {
        count++;
    }

    public void run() {
        for (int i = 0; i < 1000; i++) increment();
    }

    public static void main(String[] args) throws InterruptedException {
        ThreadCounterDemo counter = new ThreadCounterDemo();
        Thread a = new Thread(counter, "A");
        Thread b = new Thread(counter, "B");
        a.start();
        b.start();
        a.join();
        b.join();
        System.out.println("synchronized count=" + counter.count);
        if (counter.count != 2000) throw new AssertionError();
    }
}
