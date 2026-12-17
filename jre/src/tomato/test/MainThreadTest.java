package tomato.test;

public class MainThreadTest {
    private static final Thread initial = Thread.currentThread();

    public static int test() {
        Thread current = Thread.currentThread();
        Thread other = new Thread("not-started");
        return current == initial && current.isAlive() && !current.isDaemon()
                && "main".equals(current.getName()) && current.getState() == Thread.State.RUNNABLE
                && current.getId() != other.getId() && !other.isAlive()
                && other.getState() == Thread.State.NEW
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (Result.report("MainThreadTest", test()) != Result.SUCCESS) throw new AssertionError();
    }
}
