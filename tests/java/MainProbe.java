package tomato.test;

public class MainProbe {
    static { System.out.println("parent"); }

    public static void main(String[] args) {
        System.out.println("main " + args[0]);
    }

    static class Child extends MainProbe {
        static { System.out.println("child"); }
        public static void main(Object[] args) { throw new AssertionError(); }
    }

    static class Hidden extends MainProbe {
        public static void main(String[] args) { System.out.println("hidden"); }
    }

    // 无效入口连父类的静态初始化也不能触发。
    static class Invalid {
        static { System.out.println("unexpected initialization"); }
    }

    static class Private extends Invalid {
        private static void main(String[] args) { throw new AssertionError(); }
    }

    static class Instance extends Invalid {
        public void main(String[] args) { throw new AssertionError(); }
    }

    static class WrongReturn extends Invalid {
        public static int main(String[] args) { return 1; }
    }

    interface Entry {
        static void main(String[] args) { System.out.println("interface"); }
    }

    static class Native {
        static { System.out.println("native"); }
        public static native void main(String[] args);
    }

    static class NativeChild extends Native {
        static { System.out.println("child"); }
    }

    static class Broken extends MainProbe {
        static {
            if (true) throw new IllegalStateException("missing settings");
        }
    }

    static class Observer extends Thread implements Thread.UncaughtExceptionHandler {
        final Thread parent = Thread.currentThread();
        public void uncaughtException(Thread thread, Throwable failure) {
            System.gc();
            System.out.println(thread.getName() + " " + failure);
        }
        public void run() {
            try {
                parent.join();
                System.out.println("joined " + parent.getState());
            } catch (InterruptedException e) {
                throw new AssertionError(e);
            }
        }
    }

    static class FailingWithWorker extends MainProbe {
        static {
            Observer observer = new Observer();
            Thread.currentThread().setUncaughtExceptionHandler(observer);
            observer.start();
            if (true) throw new AssertionError("boot error");
        }
    }

    static class Implements extends Invalid implements Entry {}
}
