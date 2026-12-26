// The initializer must be able to block on an ordinary Java monitor while other
// threads wait for the class and the collector visits the nested Java stacks.
public class InitializationProbe {
    static final Object gate = new Object();
    static volatile boolean entered;
    static int attempts, failures, childRuns;

    static void check(boolean ok) {
        if (!ok) throw new AssertionError();
    }

    static class Lazy {
        static int first = readLast(); // Recursive access by the owner sees the default value.
        static int last = initialize();
        static int readLast() { return last; }
        static int initialize() {
            attempts++;
            int[] keep = {42};
            entered = true;
            synchronized (gate) { return keep[0]; }
        }
    }

    static class Broken {
        static int value = fail();
        static int fail() {
            failures++;
            entered = true;
            synchronized (gate) { throw new IllegalStateException("failed"); }
        }
    }

    static class Child extends Broken {
        static int own = ++childRuns;
    }

    static class Reader extends Thread {
        final boolean fail;
        volatile boolean started;
        int result;

        Reader(boolean fail) { this.fail = fail; }
        public void run() {
            started = true;
            try {
                result = fail ? Child.own : Lazy.first + Lazy.readLast();
            } catch (ExceptionInInitializerError e) {
                if (e.getCause() instanceof IllegalStateException) result = -1;
            } catch (NoClassDefFoundError e) {
                result = -2;
            }
        }
    }

    static void race(boolean fail) throws Exception {
        entered = false;
        Reader[] group = new Reader[8];
        for (int i = 0; i < group.length; i++) group[i] = new Reader(fail);
        synchronized (gate) {
            group[0].start();
            while (!entered || group[0].getState() != Thread.State.BLOCKED) Thread.yield();
            for (int i = 1; i < group.length; i++) group[i].start();
            for (Reader reader : group) while (!reader.started) Thread.yield();
            System.gc();
        }
        for (int i = 0; i < group.length; i++) {
            group[i].join();
            check(group[i].result == (fail ? (i == 0 ? -1 : -2) : 42));
        }
        if (fail) {
            try { int ignored = Broken.value; throw new AssertionError(); }
            catch (NoClassDefFoundError expected) {}
            check(failures == 1 && childRuns == 0);
            System.out.println("tomato/test/FailedParentInitialization passed");
        } else {
            check(attempts == 1 && Lazy.first == 0 && Lazy.last == 42);
            System.out.println("tomato/test/BlockedClassInitialization passed");
        }
    }

    static final Error original = new AssertionError("initializer");

    static class FailingError {
        static int value = fail();
        static int fail() { throw original; }
    }

    public static void main(String[] args) throws Exception {
        race(false);
        race(true);
        try { int ignored = FailingError.value; throw new AssertionError(); }
        catch (Error error) { check(error == original); }
        try { int ignored = FailingError.value; throw new AssertionError(); }
        catch (NoClassDefFoundError expected) {}
        System.out.println("tomato/test/InitializationErrorIdentity passed");
    }
}
