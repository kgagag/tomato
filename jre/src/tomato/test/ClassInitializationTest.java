package tomato.test;

public class ClassInitializationTest {
    private static int parentCalls, childCalls;

    static class Parent {
        static int value = ++parentCalls;
        static int read() { return value; }
    }

    static class Child extends Parent {
        static { childCalls++; }
    }

    static class Writer extends Parent {
        static { childCalls++; }
    }

    static class Caller extends Parent {
        static { childCalls++; }
    }

    public static int testRead() {
        return Child.value == 1 && parentCalls == 1 && childCalls == 0
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testWrite() {
        Writer.value = 42;
        return Parent.value == 42 && parentCalls == 1 && childCalls == 0
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testInvoke() {
        if (Caller.read() != Parent.value || parentCalls != 1 || childCalls != 0)
            return Result.FAILED;
        new Caller();
        new Caller();
        return childCalls == 1 && parentCalls == 1 ? Result.SUCCESS : Result.FAILED;
    }

    private static int order;

    static int mark(int digit) {
        order = order * 10 + digit;
        return digit;
    }

    interface Plain {
        int value = mark(9);
    }

    interface WithDefault {
        int value = mark(2);
        default int read() { return value; }
    }

    interface Sub extends WithDefault {}
    static class Base {
        static { mark(1); }
    }

    static class Impl extends Base implements Plain, Sub {
        static { mark(3); }
    }

    public static int testOrder() {
        new Impl();
        return order == 123 && Plain.value == 9 && order == 1239 ? Result.SUCCESS : Result.FAILED;
    }

    private static int lookups;
    static class Target {
        static int value = ++lookups;
    }

    public static int testLoadClass() {
        try {
            ClassLoader loader = Target.class.getClassLoader();
            return loader != null && loader.loadClass(Target.class.getName()) == Target.class
                    && Target[].class.getClassLoader() == loader && int[].class.getClassLoader() == null
                    && lookups == 0 ? Result.SUCCESS : Result.FAILED;
        } catch (ClassNotFoundException e) {
            return Result.FAILED;
        }
    }

    public static int testForName() {
        try {
            String name = "tomato.test.ClassInitializationTest$Target";
            if (Class.forName("[L" + name + ";") != Target[].class) return Result.FAILED;
            Class<?> type = Class.forName(name, false, Target.class.getClassLoader());
            if (type != Target.class || !name.equals(type.getName())
                    || type.getDeclaredFields().length != 1 || lookups != 0)
                return Result.FAILED;
            return Class.forName(name) == type && lookups == 1 && Target.value == 1
                    ? Result.SUCCESS : Result.FAILED;
        } catch (ClassNotFoundException e) {
            return Result.FAILED;
        }
    }

    private static int attempts;
    static class Broken {
        static int value = fail();
        static int fail() {
            attempts++;
            throw new IllegalStateException();
        }
    }

    public static int testFailure() {
        try {
            return Broken.value;
        } catch (ExceptionInInitializerError first) {
            if (!(first.getCause() instanceof IllegalStateException)) return Result.FAILED;
        } catch (Throwable wrong) {
            return Result.FAILED;
        }
        try {
            new Broken();
            return Result.FAILED;
        } catch (NoClassDefFoundError expected) {
            return attempts == 1 ? Result.SUCCESS : Result.FAILED;
        }
    }

    static class Counter { static int value; }
    static class Alias extends Counter {
        static { aliasInitialized = true; }
    }
    private static boolean aliasInitialized;

    public static int testCachedStatic() {
        Counter.value = 1;
        for (int i = 0; i < 4; i++) {
            Alias.value++;
            if (Counter.value != 2 * i + 2 || aliasInitialized) return Result.FAILED;
            Counter.value++;
        }
        return Alias.value == 9 ? Result.SUCCESS : Result.FAILED;
    }

    static class Failing {
        static int value = initialize();
        static int initialize() {
            // 递归访问正在初始化的类，预先命中 new 和 getstatic 的缓存。
            if (makeFailing() != null && readFailing() == 0) throw new IllegalStateException();
            return 1;
        }
    }

    private static Failing makeFailing() { return new Failing(); }
    private static int readFailing() { return Failing.value; }

    public static int testCachedFailure() {
        try {
            makeFailing();
            return Result.FAILED;
        } catch (ExceptionInInitializerError first) {
            if (!(first.getCause() instanceof IllegalStateException)) return Result.FAILED;
        }
        try {
            makeFailing();
            return Result.FAILED;
        } catch (NoClassDefFoundError expected) {
            try {
                return readFailing();
            } catch (NoClassDefFoundError again) {
                return Result.SUCCESS;
            }
        }
    }

    public static void main(String[] args) {
        if (Result.report("ClassInitializationTest", testRead()) != Result.SUCCESS)
            throw new AssertionError("testRead");
        if (Result.report("ClassInitializationTest", testWrite()) != Result.SUCCESS)
            throw new AssertionError("testWrite");
        if (Result.report("ClassInitializationTest", testInvoke()) != Result.SUCCESS)
            throw new AssertionError("testInvoke");
        Result.check("ClassInitializationTest", testLoadClass(), "testLoadClass");
        if (Result.report("ClassInitializationTest", testForName()) != Result.SUCCESS)
            throw new AssertionError("testForName");
        if (Result.report("ClassInitializationTest", testOrder()) != Result.SUCCESS)
            throw new AssertionError("testOrder");
        if (Result.report("ClassInitializationTest", testFailure()) != Result.SUCCESS)
            throw new AssertionError("testFailure");
        Result.check("ClassInitializationTest", testCachedStatic(), "testCachedStatic");
        Result.check("ClassInitializationTest", testCachedFailure(), "testCachedFailure");
    }
}
