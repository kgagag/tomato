// Helper is already initialized when it reads a field on the still-initializing owner.
public class RetryProbe {
    static int value = 3;
    static int initial;

    static class Values {
        static int left = 41, right = 42;
    }

    // The first field stays unresolved. Resolving only the second must allow a retry.
    static int choose(boolean left) {
        return left ? Values.left : Values.right;
    }

    static String text() { return "ready after ldc"; }
    static Class<?> type() { return Values.class; }
    static Values[] array() { return new Values[2]; }
    static class Parent { int n = 7; }
    static class Child extends Parent {}
    static Child create() { return new Child(); }
    static int inherited(Child child) { return child.n; }

    static class Helper {
        static int read(int x) { return value + x; }

        static int sum(int n) {
            int result = 0;
            for (int i = 0; i < n; i++) result += value;
            return result;
        }

        // This entry is unsupported even after class initialization.
        static synchronized int locked(int x) { return x + 1; }
    }

    static {
        initial = Helper.sum(8192);
        for (int i = 0; i < 1024; i++) initial += Helper.read(i) + Helper.locked(i);
        value = 17;
    }

    public static void main(String[] args) throws Exception {
        int result = 0;
        for (int round = 0; round < 6; round++) {
            result += Helper.sum(8192);
            result += text().length() + array().length + type().getName().length();
            result += inherited(create());
            result += choose(false);
            for (int i = 0; i < 1024; i++) result += Helper.read(i) + Helper.locked(i);
            Thread.sleep(10);
        }
        System.out.println(initial);
        System.out.println(result);
    }
}
