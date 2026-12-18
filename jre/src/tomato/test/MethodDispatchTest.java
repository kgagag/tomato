package tomato.test;

import tomato.test.dispatch.PackageBase;

public class MethodDispatchTest {
    interface Base {
        long mix(int x, long y, double z, int[] rest);
        int pick(int n);
    }

    interface Derived extends Base {}

    static class Parent {
        int pick(long n) { return 10; }
        public int pick(int n) { return 20; }
        public long mix(int x, long y, double z, int[] rest) {
            return x + y + (long) (z * 4) + rest[0];
        }
    }

    static class Child extends Parent implements Derived {
        public int pick(int n) { return super.pick(n) + 1; }
    }

    private int constant() { return 1; }

    public static int testInterfaceSlots() {
        Derived receiver = new Child();
        long result = 5L + receiver.mix(3, 4294967297L, 1.25, new int[]{7});
        return result == 4294967317L ? Result.SUCCESS : Result.FAILED;
    }

    public static int testOverloadAndOverride() {
        Child child = new Child();
        Parent parent = child;
        Base base = child;
        return parent.pick(1) == 21 && parent.pick(1L) == 10 && base.pick(1) == 21
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testNullReceivers() {
        Derived receiver = null;
        MethodDispatchTest obj = null;
        int caught = 0;
        try {
            receiver.mix(0, 7L, 0.5, null);
        } catch (NullPointerException expected) {
            caught++;
        }
        try {
            obj.constant();
        } catch (NullPointerException expected) {
            caught++;
        }
        return caught == 2 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testInterfaceThrow() {
        Base receiver = new Child();
        try {
            receiver.mix(0, 42L, 0.5, null);
        } catch (NullPointerException expected) {
            return receiver.pick(1) == 21 ? Result.SUCCESS : Result.FAILED;
        }
        return Result.FAILED;
    }

    public static int testArrayObjectMethod() {
        Object array = new int[1000];
        return array.getClass() == int[].class && array.equals(array)
                ? Result.SUCCESS : Result.FAILED;
    }

    static class ForeignChild extends PackageBase {
        public int value() { return 2; }
        public int hidden() { return 10; }
        int sum(ForeignChild other) { return other.number + other.twice(); }
    }

    static class Leaf extends PackageBase.Local {
        public int value() { return 5; }
    }

    static class OverrideChild extends PackageBase.Visible {
        @Override public int value() { return 7; }
    }

    interface Named {
        default int value() { return 8; }
    }

    static class NamedChild extends ForeignChild implements Named {}

    static class PrivateParent {
        private int value() { return 12; }
    }
    static class DefaultChild extends PrivateParent implements Named {}

    public static int testPrivateAndDefault() {
        Named named = new DefaultChild();
        return named.value() == 8 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testAcrossPackages() {
        ForeignChild obj = new ForeignChild();
        return obj.read() == 1 && obj.value() == 2 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testLocalOverride() {
        Leaf obj = new Leaf();
        return obj.read() == 3 && obj.value() == 5 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testTransitiveOverride() {
        PackageBase obj = new OverrideChild();
        return obj.read() == 7 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testProtected() {
        return new ForeignChild().sum(new ForeignChild()) == 18 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testDefaultMethod() {
        NamedChild obj = new NamedChild();
        Named named = obj;
        return named.value() == 2 && obj.read() == 1 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testPrivate() {
        return new ForeignChild().readPrivate() == 9 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Result.check("MethodDispatchTest", testInterfaceSlots(), "testInterfaceSlots");
        Result.check("MethodDispatchTest", testOverloadAndOverride(), "testOverloadAndOverride");
        Result.check("MethodDispatchTest", testNullReceivers(), "testNullReceivers");
        Result.check("MethodDispatchTest", testInterfaceThrow(), "testInterfaceThrow");
        Result.check("MethodDispatchTest", testArrayObjectMethod(), "testArrayObjectMethod");
        Result.check("MethodDispatchTest", testAcrossPackages(), "testAcrossPackages");
        Result.check("MethodDispatchTest", testLocalOverride(), "testLocalOverride");
        Result.check("MethodDispatchTest", testTransitiveOverride(), "testTransitiveOverride");
        Result.check("MethodDispatchTest", testProtected(), "testProtected");
        Result.check("MethodDispatchTest", testDefaultMethod(), "testDefaultMethod");
        Result.check("MethodDispatchTest", testPrivateAndDefault(), "testPrivateAndDefault");
        Result.check("MethodDispatchTest", testPrivate(), "testPrivate");
    }
}
