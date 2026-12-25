import sun.misc.Unsafe;
import java.io.DataInputStream;
import java.io.FileInputStream;

// Java 8 only. These three methods were removed from later JDKs.
@SuppressWarnings("deprecation")
public class MonitorProbe extends Thread {
    static final Unsafe U = UnsafeProbe.U;
    static final Object lock = new Object();
    static volatile int stage;

    static void define(String path) throws Exception {
        try (DataInputStream input = new DataInputStream(new FileInputStream(path))) {
            byte[] bytes = new byte[input.available()];
            input.readFully(bytes);
            Class<?> c = U.defineClass("DefinedByUnsafe", bytes, 0, bytes.length,
                                       MonitorProbe.class.getClassLoader(), null);
            UnsafeProbe.check(c.getName().equals("DefinedByUnsafe"), "class name");
            UnsafeProbe.check(c.newInstance().toString().equals("defined"), "defined method");
        }
        System.out.println("defineClass passed");
    }

    public void run() {
        if (U.tryMonitorEnter(lock)) throw new AssertionError("acquired another thread's lock");
        try {
            U.monitorExit(lock);
            throw new AssertionError("released another thread's lock");
        } catch (IllegalMonitorStateException expected) {
            stage = 1;
        }
        U.monitorEnter(lock);
        try {
            if (stage != 2 || !Thread.holdsLock(lock)) throw new AssertionError("ownership");
            stage = 3;
        } finally {
            U.monitorExit(lock);
        }
    }

    static void test() throws Exception {
        MonitorProbe worker = new MonitorProbe();
        synchronized (lock) {
            UnsafeProbe.check(U.tryMonitorEnter(lock), "reentrant try");
            U.monitorEnter(lock);
            U.monitorExit(lock);
            U.monitorExit(lock);
            UnsafeProbe.check(Thread.holdsLock(lock), "reentrant depth");
            worker.start();
            while (stage == 0 && worker.isAlive()) Thread.yield();
            UnsafeProbe.check(stage == 1, "contention");
            System.gc();
            stage = 2;
        }
        worker.join();
        UnsafeProbe.check(stage == 3 && U.tryMonitorEnter(lock), "acquire after release");
        U.monitorExit(lock);
        UnsafeProbe.check(!Thread.holdsLock(lock), "last exit");
        System.out.println("monitors passed");
    }
}

class DefinedByUnsafe {
    public String toString() { return "defined"; }
}
