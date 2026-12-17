package tomato.test;

public class ArrayBoundsTest {
    private static boolean rejectsIndex(int[] values, int index) {
        try {
            int ignored = values[index];
            return false;
        } catch (ArrayIndexOutOfBoundsException expected) {
            // 同一个越界下标也不能写入。
        }
        try {
            values[index] = 99;
            return false;
        } catch (ArrayIndexOutOfBoundsException expected) {
            return true;
        }
    }

    public static int test() {
        int[] values = {11, 22};
        if (!rejectsIndex(values, -1)) return Result.FAILED;
        if (!rejectsIndex(values, values.length)) return Result.FAILED;
        if (!rejectsIndex(new int[0], 0)) return Result.FAILED;
        return values[0] == 11 && values[1] == 22 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
