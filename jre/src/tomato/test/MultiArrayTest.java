package tomato.test;

public class MultiArrayTest {
    public static int testZeroDimension() {
        int[][][] outer = new int[0][2][3];
        int[][][][] inner = new int[2][0][3][4];
        return outer.length == 0 && inner.length == 2 && inner[0].length == 0
                && inner[1].length == 0 && inner[0] != inner[1]
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testPartialAllocation() {
        int[][][] values = new int[2][3][];
        if (values[0][1] != null || values[1][2] != null) return Result.FAILED;
        values[0][1] = new int[]{42};
        return values[0][1][0] == 42 && values[1][1] == null
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testIndependentRows() {
        long[][][] values = new long[2][2][2];
        values[0][1][1] = Long.MIN_VALUE;
        return values[0][1][1] == Long.MIN_VALUE && values[1][1][1] == 0
                && values[0][0][1] == 0 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (testZeroDimension() != Result.SUCCESS) throw new AssertionError("testZeroDimension");
        if (testPartialAllocation() != Result.SUCCESS) throw new AssertionError("testPartialAllocation");
        if (testIndependentRows() != Result.SUCCESS) throw new AssertionError("testIndependentRows");
    }
}
