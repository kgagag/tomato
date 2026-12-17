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

    public static void main(String[] args) {
        if (testLongAssignment() != Result.SUCCESS) throw new AssertionError("testLongAssignment");
        if (testFieldIncrement() != Result.SUCCESS) throw new AssertionError("testFieldIncrement");
        if (testArrayIncrement() != Result.SUCCESS) throw new AssertionError("testArrayIncrement");
    }
}
