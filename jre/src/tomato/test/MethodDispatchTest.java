package tomato.test;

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

    public static void main(String[] args) {
        if (testInterfaceSlots() != Result.SUCCESS) throw new AssertionError("testInterfaceSlots");
        if (testOverloadAndOverride() != Result.SUCCESS) throw new AssertionError("testOverloadAndOverride");
        if (testNullReceivers() != Result.SUCCESS) throw new AssertionError("testNullReceivers");
        if (testInterfaceThrow() != Result.SUCCESS) throw new AssertionError("testInterfaceThrow");
        if (testArrayObjectMethod() != Result.SUCCESS) throw new AssertionError("testArrayObjectMethod");
    }
}
