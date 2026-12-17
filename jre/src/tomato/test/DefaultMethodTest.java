package tomato.test;

public class DefaultMethodTest {
    static int initialized;

    static int mark() { return ++initialized; }

    interface Root {
        default int value() { return 10; }
        default int value(int offset) { return value() + offset; }
        static int twice(int n) { return 2 * n; }
    }
    interface Left extends Root {}
    interface Right extends Root {
        default int value() { return 20; }
    }
    interface Unrelated {
        int SENTINEL = mark();
    }
    static class Inherited implements Left, Unrelated {}
    static class Diamond implements Left, Right {}
    static class Override implements Right {
        public int value() { return Right.super.value() + 5; }
    }
    static class Parent {
        public int value() { return 99; }
    }
    static class Child extends Parent implements Right {}

    public static int testInherited() {
        Inherited obj = new Inherited();
        Root receiver = obj;
        return receiver.value() == 10 && obj.value(3) == 13 && initialized == 0
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testSpecificDefault() {
        Root obj = new Diamond();
        return obj.value() == 20 && obj.value(2) == 22 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testClassWins() {
        Right obj = new Child();
        return obj.value() == 99 && obj.value(1) == 100 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testExplicitSuper() {
        Root obj = new Override();
        return obj.value() == 25 && Root.twice(6) == 12 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (testInherited() != Result.SUCCESS) throw new AssertionError("testInherited");
        if (testSpecificDefault() != Result.SUCCESS) throw new AssertionError("testSpecificDefault");
        if (testClassWins() != Result.SUCCESS) throw new AssertionError("testClassWins");
        if (testExplicitSuper() != Result.SUCCESS) throw new AssertionError("testExplicitSuper");
    }
}
