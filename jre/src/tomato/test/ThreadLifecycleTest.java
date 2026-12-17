package tomato.test;

public class ThreadLifecycleTest {
    private static class Child extends Thread {
        boolean ok;
        Child() { super("child"); }
        public void run() {
            ok = currentThread() == this && isAlive() && "child".equals(getName());
        }
    }

    public static int test() throws InterruptedException {
        Child t = new Child();
        t.start();
        t.join();
        try {
            t.start();
            return Result.FAILED;
        } catch (IllegalThreadStateException expected) {
            return t.ok && !t.isAlive() && t.getState() == Thread.State.TERMINATED
                    ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static void main(String[] args) throws InterruptedException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
