package tomato.test;

public class NegativeArraySizeTest {
    public static int test() {
        int caught = 0;
        try {
            int[] values = new int[-1];
        } catch (NegativeArraySizeException expected) {
            caught++;
        }
        try {
            Object[] objects = new Object[-2];
        } catch (NegativeArraySizeException expected) {
            caught++;
        }
        try {
            // 即使外层长度为 0，也必须检查内层长度。
            int[][] matrix = new int[0][-1];
        } catch (NegativeArraySizeException expected) {
            caught++;
        }
        int[] empty = new int[0];
        return caught == 3 && empty.length == 0 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
