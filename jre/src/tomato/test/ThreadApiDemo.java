package tomato.test;

// 每项独立检查，避免一个缺失的 Native 掩盖后续结果。
public class ThreadApiDemo {
    private static final Object lock = new Object();

    private static String check(int index) throws InterruptedException {
        switch (index) {
            case 0:
                Thread.yield();
                return "ok";
            case 1:
                Thread.sleep(1);
                return "ok";
            case 2:
                return String.valueOf(Thread.currentThread().isInterrupted());
            case 3:
                synchronized (lock) {
                    return String.valueOf(Thread.holdsLock(lock));
                }
            case 4:
                synchronized (lock) {
                    lock.wait(1);
                }
                return "ok";
            case 5:
                synchronized (lock) {
                    lock.notify();
                }
                return "ok";
            case 6:
                synchronized (lock) {
                    lock.notifyAll();
                }
                return "ok";
            case 7:
                try {
                    lock.notifyAll();
                    return "returned";
                } catch (IllegalMonitorStateException expected) {
                    return "IllegalMonitorStateException";
                }
            default:
                throw new AssertionError();
        }
    }

    public static void main(String[] args) throws InterruptedException {
        String[] names = {"yield", "sleep", "isInterrupted", "holdsLock",
                "wait(1)", "notify", "notifyAll", "notifyAll without lock"};
        String[] expected = {"ok", "ok", "false", "true",
                "ok", "ok", "ok", "IllegalMonitorStateException"};
        int failures = 0;
        for (int i = 0; i < names.length; i++) {
            String value;
            try {
                value = check(i);
            } catch (UnsatisfiedLinkError missing) {
                value = missing.getMessage();
            }
            System.out.println(names[i] + "=" + value);
            if (!expected[i].equals(value)) failures++;
        }
        if (failures != 0) throw new AssertionError(failures);
    }
}
