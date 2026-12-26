// A is compiled. B is synchronized so it must run in the interpreter. C becomes hot inside B.
public final class TieredProbe {
    static int before, after, calls, caught;
    static byte[] pressure;
    static final RuntimeException FAILURE = new IllegalStateException();
    static final class Box {
        final int value;
        Box(int x) { value = x; }
    }

    static int leaf(int n) { return n * 31 + 1; }

    static synchronized long middle(int n, double d) {
        calls++;
        pressure = new byte[32768];
        if (n % 29 == 7) throw FAILURE;
        return (long) d + leaf(n);
    }

    static long outer(int n) {
        Box onlyInParent = new Box(n);
        before++;
        try {
            long value = 23L + middle(n, 3.0);
            after++;
            return value + onlyInParent.value;
        } catch (RuntimeException ex) {
            if (ex != FAILURE) throw new AssertionError();
            caught++;
            return -onlyInParent.value;
        }
    }

    static int writes;
    // Large enough to be called through its own entry in both compilation tiers.
    static Box transform(long input, double fraction, Box value, int divisor) {
        writes++;
        switch (divisor) {
            case 3: case 8: case 13: case 18: case 23: case 28: case 33: case 38:
            case 43: case 48: case 53: case 58: case 63: case 68: case 73: case 78:
                input += 2;
        }
        int quotient = (int) (input / divisor);
        return new Box(quotient + (int) fraction + value.value);
    }

    static int aggregate(Box input, int n) {
        try {
            return 42 + transform(3L * n, 9.5, input, n % 37).value;
        } catch (ArithmeticException ex) {
            return -n;
        }
    }

    static int sum(int[] array, int end) {
        int total = 0;
        for (int i = 0; i < end; i++) total += array[i];
        return total;
    }

    static int change(int[] first, int[] second) {
        int total = 0;
        for (int i = 0; i < 4; ++i) {
            total += first[i];
            if (i == 1) first = second;
        }
        return total;
    }

    static int visits;

    static int descend(int n, boolean fail) {
        visits++;
        if (n == 0) {
            if (fail) throw FAILURE;
            return 0;
        }
        return 1 + descend(n - 1, fail);
    }

    interface Op { int apply(int x); }

    static int dispatch(Op op, int x) {
        return op.apply(x) + 1;
    }

    static void exerciseCalls() {
        Op[] ops = {
            x -> x, x -> x + 1, x -> x + 2, x -> x + 3,
            x -> x + 4, x -> x + 5, x -> x + 6, x -> x + 7,
            x -> x + 8, x -> x + 9, x -> x + 10, x -> x + 11
        };
        for (int i = 0; i < 4000; ++i) {
            int index = i < 500 ? 0 : i % ops.length;
            if (dispatch(ops[index], i) != i + index + 1) throw new AssertionError("wrong target");
        }
        for (int i = 0; i < 40; ++i) {
            if (descend(80, false) != 80) throw new AssertionError("lost return");
            try {
                descend(80, true);
                throw new AssertionError("missing exception");
            } catch (RuntimeException ex) {
                if (ex != FAILURE) throw new AssertionError();
            }
        }
        if (visits != 40 * 2 * 81) throw new AssertionError("replayed recursive write");
    }

    static int counter, failed;
    static final Object lock = new Object();

    static int lockedDivide(Object monitor, int divisor) {
        synchronized (monitor) {
            synchronized (monitor) {
                return 42 / divisor;
            }
        }
    }

    static void checkMonitor() {
        for (int i = 0; i < 400; i++) {
            if (lockedDivide(lock, 2) != 21) throw new AssertionError("reentrant lock");
        }
        if (Thread.holdsLock(lock)) throw new AssertionError("lock leaked");
        synchronized (lock) {
            try { lockedDivide(lock, 0); throw new AssertionError("missing exception"); }
            catch (ArithmeticException expected) {}
            if (!Thread.holdsLock(lock)) throw new AssertionError("lost outer lock");
        }
        if (Thread.holdsLock(lock)) throw new AssertionError("lock leaked on exception");
        try { lockedDivide(null, 1); throw new AssertionError("null monitor"); }
        catch (NullPointerException expected) {}
    }

    static java.util.function.LongSupplier capture(Box box, long value, double d) {
        return () -> box.value + value + (long)d;
    }

    static void increment(int n) {
        // Exercise monitorenter, a captured invokedynamic and both monitorexit edges.
        synchronized (lock) {
            java.util.function.IntSupplier delta = () -> (n & 1) + 1;
            counter += delta.getAsInt();
            if (n % 41 == 0) {
                failed++;
                throw FAILURE;
            }
        }
    }

    static Thread a, b;

    static boolean onThread(Thread expected) {
        return Thread.currentThread() == expected;
    }

    static void worker(Thread expected) {
        for (int i = 0; i < 2000; i++) {
            if (!onThread(expected)) throw new AssertionError("stale currentThread");
            try {
                increment(i);
            } catch (RuntimeException ex) {
                if (ex != FAILURE) throw new AssertionError();
            }
        }
    }

    public static synchronized void main(String[] args) throws Exception {
        long sum = 0;
        for (int i = 0; i < 4000; i++) sum += outer(i);
        if (calls != 4000 || before != calls || after + caught != calls) throw new AssertionError();
        Box input = new Box(17);
        for (int i = 0; i < 6000; ++i) sum += aggregate(input, i);
        if (writes != 6000) throw new AssertionError("replayed call");
        int[] first = {1, 2, 3, 4}, second = {5, 6, 7, 8};
        for (int i = 0; i < 3000; ++i) {
            if (sum(first, 4) != 10 || change(first, second) != 18) throw new AssertionError();
        }
        if (sum(null, 0) != 0) throw new AssertionError();
        try {
            sum(null, 1);
            throw new AssertionError();
        } catch (NullPointerException expected) {}
        try {
            sum(first, 5);
            throw new AssertionError();
        } catch (ArrayIndexOutOfBoundsException expected) {}

        for (int i = 0; i < 1000; ++i) {
            java.util.function.LongSupplier a = capture(input, 4000000000L + i, i + 0.25);
            java.util.function.LongSupplier b = capture(input, -i, 0.5);
            if (a.getAsLong() != 4000000017L + 2 * i || b.getAsLong() != 17 - i)
                throw new AssertionError("lost capture");
        }
        exerciseCalls();
        checkMonitor();
        // Keep the compiled version live while the workers request their entries.
        for (int i = 0; i < 400; i++) increment(1);
        counter = 0;
        Thread main = Thread.currentThread();
        for (int i = 0; i < 400; i++) {
            if (!onThread(main)) throw new AssertionError("main thread");
        }
        a = new Thread(() -> worker(a));
        b = new Thread(() -> worker(b));
        a.start();
        b.start();
        a.join();
        b.join();
        if (counter != 6000 || failed != 98) throw new AssertionError("lost updates");
        System.out.println(counter);
        System.out.println(failed);
        System.out.println(sum);
        System.out.println(after);
        System.out.println(caught);
    }
}
