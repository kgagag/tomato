package tomato.test;

// 对照组。直接调用 run() 不会创建子线程。
public class ThreadRunDemo {
    public static void main(String[] args) throws InterruptedException {
        final Thread[] caller = new Thread[1];
        Thread worker = new Thread(new Runnable() {
            public void run() {
                caller[0] = Thread.currentThread();
            }
        }, "worker");
        worker.run();
        worker.join();
        if (caller[0] != Thread.currentThread() || worker.isAlive()
                || worker.getState() != Thread.State.NEW) throw new AssertionError();
        System.out.println("run() caller=" + caller[0].getName() + ", worker=" + worker.getState());
    }
}
