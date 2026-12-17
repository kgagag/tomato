package tomato.test;

// 两个 Thread 子类实例各算一半，主线程 join 后汇总。
public class ThreadSumDemo extends Thread {
    private final int from;
    private final int to;
    private int sum;
    private Thread caller;

    ThreadSumDemo(String name, int from, int to) {
        super(name);
        this.from = from;
        this.to = to;
    }

    public void run() {
        caller = Thread.currentThread();
        for (int i = from; i <= to; i++) sum += i;
    }

    public static void main(String[] args) throws InterruptedException {
        ThreadSumDemo a = new ThreadSumDemo("A", 1, 50);
        ThreadSumDemo b = new ThreadSumDemo("B", 51, 100);
        a.start();
        b.start();
        a.join();
        b.join();
        if (a.caller != a || b.caller != b || a.isAlive() || b.isAlive()
                || a.sum != 1275 || b.sum != 3775) throw new AssertionError();
        System.out.println("A=" + a.sum + ", B=" + b.sum + ", total=" + (a.sum + b.sum));
    }
}
