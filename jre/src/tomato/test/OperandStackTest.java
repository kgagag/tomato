package tomato.test;

public class OperandStackTest {
    private double value;

    public static int testLongAssignment() {
        long a;
        long b = a = 0x100000001L;
        return a == b && b == 0x100000001L ? Result.SUCCESS : Result.FAILED;
    }

    public static int testFieldIncrement() {
        OperandStackTest obj = new OperandStackTest();
        obj.value = 7.5;
        double old = obj.value++;
        return old == 7.5 && obj.value == 8.5 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testArrayIncrement() {
        long[] a = {9L};
        long old = a[0]++;
        int[] b = {3};
        int next = ++b[0];
        return old == 9 && a[0] == 10 && next == 4 && b[0] == 4
                ? Result.SUCCESS : Result.FAILED;
    }

    private interface Mixed {
        long combine(long a, double b, long[] c);
    }

    private static class Combiner implements Mixed {
        public long combine(long a, double b, long[] c) {
            return a + (long) b + c[0];
        }
    }

    public static int testInterfaceSlots() {
        Mixed m = new Combiner();
        long result = m.combine(0x100000000L, -2.5, new long[]{7});
        return result == 0x100000005L ? Result.SUCCESS : Result.FAILED;
    }

    public static int testNarrowArrayElements() {
        int n = 65535;
        byte[] bytes = {(byte)n};
        short[] shorts = {(short)n};
        char[] chars = {(char)n};
        boolean[] flags = {false, true};
        return bytes[0] == -1 && shorts[0] == -1 && chars[0] == n && !flags[0] && flags[1]
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testArrayOfArrays() {
        Object[] rows = new int[2][];
        rows[0] = new int[]{42};
        try {
            rows[1] = new long[]{1};
            return Result.FAILED;
        } catch (ArrayStoreException expected) {
            return ((int[])rows[0])[0] == 42 && rows[1] == null ? Result.SUCCESS : Result.FAILED;
        }
    }

    private static long addLarge(int n) {
        long sum = 0;
        for (int i = 0; i < n; i++) sum += 0x100000001L;
        return sum;
    }

    public static int testRepeatedConstants() {
        long sum = 0;
        for (int i = 0; i < 4; i++) {
            sum += 100000;
            sum += addLarge(i);
        }
        return sum == 400000L + 6L * 0x100000001L ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Result.check("OperandStackTest", testRepeatedConstants(), "testRepeatedConstants");
        Result.check("OperandStackTest", testLongAssignment(), "testLongAssignment");
        Result.check("OperandStackTest", testFieldIncrement(), "testFieldIncrement");
        Result.check("OperandStackTest", testArrayIncrement(), "testArrayIncrement");
        Result.check("OperandStackTest", testArrayOfArrays(), "testArrayOfArrays");
        Result.check("OperandStackTest", testNarrowArrayElements(), "testNarrowArrayElements");
        Result.check("OperandStackTest", testInterfaceSlots(), "testInterfaceSlots");
    }
}
