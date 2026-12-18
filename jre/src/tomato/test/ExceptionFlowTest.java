package tomato.test;

public class ExceptionFlowTest {
    private static int order;

    static class Signal extends RuntimeException {
        final int code;
        Signal(int code) { this.code = code; }
    }

    private static int divide(int n) { return 40 / n; }
    private static int call(int n) { return 2 + divide(n); }

    private static void propagate(Signal signal) {
        try {
            throw signal;
        } catch (Signal caught) {
            order = order * 10 + 1;
            throw caught;
        } finally {
            order = order * 10 + 2;
        }
    }

    private static int returnBeforeFinally() {
        try {
            return order;
        } finally {
            order++;
        }
    }

    private static int overrideThrow() {
        try {
            throw new Signal(1);
        } finally {
            return 7;
        }
    }

    public static int testRethrow() {
        Signal original = new Signal(47);
        order = 0;
        try {
            try {
                propagate(original);
            } finally {
                order = order * 10 + 3;
            }
        } catch (Signal caught) {
            return caught == original && caught.code == 47 && order == 123
                    ? Result.SUCCESS : Result.FAILED;
        }
        return Result.FAILED;
    }

    public static int testHandlerOrder() {
        try {
            return call(0);
        } catch (IllegalArgumentException wrong) {
            return Result.FAILED;
        } catch (ArithmeticException expected) {
            return call(5) == 10 ? Result.SUCCESS : Result.FAILED;
        } catch (RuntimeException wrong) {
            return Result.FAILED;
        }
    }

    public static int testFinallyReturn() {
        order = 4;
        int saved = returnBeforeFinally();
        return saved == 4 && order == 5 && overrideThrow() == 7
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testFinallyReplacesException() {
        try {
            try {
                call(0);
            } finally {
                throw new Signal(77);
            }
        } catch (Signal replacement) {
            return replacement.code == 77 ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static int testNullThrow() {
        try {
            throw null;
        } catch (NullPointerException expected) {
            return Result.SUCCESS;
        }
    }

    public static int testSynchronizedExit() {
        Object lock = new Object();
        try {
            synchronized (lock) {
                synchronized (lock) { call(0); }
            }
        } catch (ArithmeticException expected) {
            synchronized (lock) { return Result.SUCCESS; }
        }
        return Result.FAILED;
    }

    public static int testNullMonitor() {
        Object lock = null;
        try {
            synchronized (lock) { return Result.FAILED; }
        } catch (NullPointerException expected) {
            return Result.SUCCESS;
        }
    }

    private static void recurse() {
        recurse();
    }

    private static int sum(int n) {
        return n == 0 ? 0 : n + sum(n - 1);
    }

    public static int testStackOverflowRecovery() {
        try {
            recurse();
            return Result.FAILED;
        } catch (StackOverflowError e) {
            return e.getMessage() == null && sum(10) == 55 ? Result.SUCCESS : Result.FAILED;
        }
    }

    private synchronized void recurseWithLock() {
        recurseWithLock();
    }

    public static int testStackOverflowUnlock() {
        ExceptionFlowTest lock = new ExceptionFlowTest();
        try {
            lock.recurseWithLock();
            return Result.FAILED;
        } catch (VirtualMachineError e) {
            return e instanceof StackOverflowError && !Thread.holdsLock(lock)
                    ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static int testStackOverflowWorker() throws InterruptedException {
        int[] result = new int[1];
        Thread worker = new Thread(() -> result[0] = testStackOverflowRecovery());
        worker.start();
        worker.join();
        return result[0];
    }

    public static void main(String[] args) throws InterruptedException {
        Result.check("ExceptionFlowTest", testRethrow(), "testRethrow");
        Result.check("ExceptionFlowTest", testHandlerOrder(), "testHandlerOrder");
        Result.check("ExceptionFlowTest", testFinallyReturn(), "testFinallyReturn");
        Result.check("ExceptionFlowTest", testFinallyReplacesException(), "testFinallyReplacesException");
        Result.check("ExceptionFlowTest", testNullThrow(), "testNullThrow");
        Result.check("ExceptionFlowTest", testSynchronizedExit(), "testSynchronizedExit");
        Result.check("ExceptionFlowTest", testNullMonitor(), "testNullMonitor");
        Result.check("ExceptionFlowTest", testStackOverflowRecovery(), "testStackOverflowRecovery");
        Result.check("ExceptionFlowTest", testStackOverflowUnlock(), "testStackOverflowUnlock");
        Result.check("ExceptionFlowTest", testStackOverflowWorker(), "testStackOverflowWorker");
    }
}
