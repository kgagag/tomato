package java.lang;

// 每个存活的 Thread 对应一个解释器栈。调度和对象监视器由 VM 管理。
public class Thread implements Runnable {
    private static long nextId;
    private static int nextName;
    private static final Thread main = new Thread("main");
    static { initMain(main); }

    private final long id;
    private String name;
    private Runnable target;
    private boolean started;
    private boolean daemon;
    ThreadLocal.Entry locals;

    private static synchronized long newId() { return ++nextId; }
    private static synchronized String newName() { return "Thread-" + nextName++; }

    public Thread() { this(null, newName()); }
    public Thread(String name) { this(null, name); }
    public Thread(Runnable target) { this(target, newName()); }

    public Thread(Runnable target, String name) {
        if (name == null) throw new NullPointerException();
        this.target = target;
        this.name = name;
        this.id = newId();
        if (main != null) daemon = currentThread().isDaemon();
    }

    private static native void initMain(Thread main);
    public static native Thread currentThread();
    private native void start0(boolean daemon);
    private native int state0();
    public static native void yield();
    public static native boolean holdsLock(Object obj);
    public static native void sleep(long millis) throws InterruptedException;
    public native void interrupt();
    private native boolean interrupted0(boolean clear);

    public synchronized void start() {
        if (started || this == main) throw new IllegalThreadStateException();
        started = true;
        start0(daemon);
    }

    public void run() {
        if (target != null) target.run();
    }

    // 通过普通虚调用分派到子类的 run，子线程的异常不进入启动者的栈。
    private void execute() {
        try {
            run();
        } catch (Throwable error) {
            UncaughtExceptionHandler h = handler != null ? handler : defaultHandler;
            if (h != null) h.uncaughtException(this, error);
            else {
                System.err.print("Exception in thread \"" + name + "\" ");
                error.printStackTrace();
            }
        } finally {
            target = null;
            locals = null;
        }
    }

    public final void join() throws InterruptedException { join(0); }

    public final synchronized void join(long millis) throws InterruptedException {
        if (millis < 0) throw new IllegalArgumentException();
        long start = System.nanoTime();
        long remaining = millis;
        while (isAlive()) {
            wait(remaining);
            if (millis > 0) {
                remaining = millis - (System.nanoTime() - start) / 1000000;
                if (remaining <= 0) break;
            }
        }
    }

    private static long roundedMillis(long millis, int nanos) {
        if (millis < 0 || nanos < 0 || nanos > 999999) throw new IllegalArgumentException();
        return nanos >= 500000 || (millis == 0 && nanos > 0) ? millis + 1 : millis;
    }

    public final void join(long millis, int nanos) throws InterruptedException {
        join(roundedMillis(millis, nanos));
    }

    public static void sleep(long millis, int nanos) throws InterruptedException {
        sleep(roundedMillis(millis, nanos));
    }

    public static boolean interrupted() { return currentThread().interrupted0(true); }
    public boolean isInterrupted() { return interrupted0(false); }
    public final boolean isAlive() { return state0() != 0; }
    public long getId() { return id; }
    public final String getName() { return name; }
    public final synchronized void setName(String name) {
        if (name == null) throw new NullPointerException();
        this.name = name;
    }
    public final boolean isDaemon() { return daemon; }
    public final synchronized void setDaemon(boolean on) {
        if (isAlive()) throw new IllegalThreadStateException();
        daemon = on;
    }

    public enum State { NEW, RUNNABLE, BLOCKED, WAITING, TIMED_WAITING, TERMINATED }

    public State getState() {
        int state = state0();
        if (state == 0) return started || this == main ? State.TERMINATED : State.NEW;
        if (state == 2) return State.BLOCKED;
        if (state == 3) return State.WAITING;
        if (state == 4) return State.TIMED_WAITING;
        return State.RUNNABLE;
    }

    public interface UncaughtExceptionHandler {
        void uncaughtException(Thread thread, Throwable error);
    }

    private UncaughtExceptionHandler handler;
    private static UncaughtExceptionHandler defaultHandler;
    public void setUncaughtExceptionHandler(UncaughtExceptionHandler h) { handler = h; }
    public UncaughtExceptionHandler getUncaughtExceptionHandler() { return handler; }
    public static void setDefaultUncaughtExceptionHandler(UncaughtExceptionHandler h) { defaultHandler = h; }
    public static UncaughtExceptionHandler getDefaultUncaughtExceptionHandler() { return defaultHandler; }
}
