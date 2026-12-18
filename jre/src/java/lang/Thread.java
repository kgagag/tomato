package java.lang;

// 每个存活的 Thread 对应一个解释器栈。调度和对象监视器由 VM 管理。
public class Thread implements Runnable {
    private static long nextId;
    private static int nextName;
    private static final Thread main = new Thread("main");

    private final long tid;
    private String name;
    private Runnable target;
    private ThreadGroup group;

    // 主线程由 VM 引导。延迟创建根组，避免在 Thread 初始化时递归初始化反射。
    private static class Groups {
        static final ThreadGroup main = new ThreadGroup(root(), "main");
        private static ThreadGroup root() {
            try {
                java.lang.reflect.Constructor<ThreadGroup> ctor = ThreadGroup.class.getDeclaredConstructor();
                ctor.setAccessible(true);
                return ctor.newInstance();
            } catch (ReflectiveOperationException ex) {
                throw new ExceptionInInitializerError(ex);
            }
        }
    }

    public final ThreadGroup getThreadGroup() {
        if (started && !isAlive()) return null;
        return group == null ? Groups.main : group;
    }
    private boolean started;
    private boolean daemon;
    private ClassLoader contextClassLoader;
    ThreadLocal.Entry locals;
    // JDK 8 的 ThreadLocalRandom 和 ConcurrentSkipListMap 按字段名取得偏移。
    long threadLocalRandomSeed;
    int threadLocalRandomProbe;
    int threadLocalRandomSecondarySeed;

    private static synchronized long newId() { return ++nextId; }
    private static synchronized String newName() { return "Thread-" + nextName++; }

    public Thread() { this(null, null, newName()); }
    public Thread(String name) { this(null, null, name); }
    public Thread(Runnable target) { this(target, newName()); }

    public Thread(Runnable target, String name) { this(null, target, name); }
    public Thread(ThreadGroup group, String name) { this(group, null, name); }
    public Thread(ThreadGroup group, Runnable target) { this(group, target, newName()); }
    // stackSize 是提示值，Tomato 的解释器栈仍使用统一的帧数上限。
    public Thread(ThreadGroup group, Runnable target, String name, long stackSize) {
        this(group, target, name);
    }
    public Thread(ThreadGroup group, Runnable target, String name) {
        if (name == null) throw new NullPointerException();
        this.target = target;
        this.name = name;
        this.tid = newId();
        if (main != null) {
            Thread parent = currentThread();
            this.group = group == null ? parent.group : group;
            daemon = parent.isDaemon();
            contextClassLoader = parent.contextClassLoader;
        }
    }

    public static native Thread currentThread();
    public ClassLoader getContextClassLoader() { return contextClassLoader; }
    public void setContextClassLoader(ClassLoader loader) { contextClassLoader = loader; }
    private native void start0(boolean daemon);
    private native int state0();
    public static native void yield();
    public static native boolean holdsLock(Object obj);
    public static native void sleep(long millis) throws InterruptedException;
    private native void interrupt0();
    private final Object blockerLock = new Object();
    private sun.nio.ch.Interruptible blocker;

    // AbstractInterruptibleChannel 在阻塞操作前后注册和清除中断回调。
    void blockedOn(sun.nio.ch.Interruptible channel) {
        synchronized (blockerLock) { blocker = channel; }
    }

    public void interrupt() {
        synchronized (blockerLock) {
            interrupt0();
            if (blocker != null) blocker.interrupt(this);
        }
    }

    private native boolean interrupted0(boolean clear);

    public synchronized void start() {
        if (started || this == main) throw new IllegalThreadStateException();
        start0(daemon);
        started = true;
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
    public long getId() { return tid; }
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
