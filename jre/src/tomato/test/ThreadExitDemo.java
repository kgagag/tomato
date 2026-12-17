package tomato.test;

// main 不调用 join。非守护线程必须完成，守护线程不应阻止进程退出。
public class ThreadExitDemo {
    public static void main(String[] args) {
        Thread daemon = new Thread(new Runnable() {
            public void run() {
                try {
                    Thread.sleep(30000);
                } catch (InterruptedException ignored) {}
            }
        });
        daemon.setDaemon(true);
        daemon.start();
        new Thread(new Runnable() {
            public void run() {
                try {
                    Thread.sleep(20);
                } catch (InterruptedException e) {
                    throw new AssertionError(e);
                }
                System.out.println("worker finished");
            }
        }).start();
    }
}
