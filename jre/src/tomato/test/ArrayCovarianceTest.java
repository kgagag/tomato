package tomato.test;

public class ArrayCovarianceTest {
    public static int test() {
        Object[] rows = new int[2][];
        rows[0] = new int[]{1};
        Object[] copy = rows.clone();
        if (copy[0] != rows[0] || !(copy instanceof int[][])) return Result.FAILED;
        try {
            copy[1] = new long[]{2};
            return Result.FAILED;
        } catch (ArrayStoreException expected) {
            Object[] src = {new int[]{3}, new double[]{4}};
            try {
                System.arraycopy(src, 0, rows, 0, 2);
                return Result.FAILED;
            } catch (ArrayStoreException mismatch) {
                return rows[0] == src[0] && rows[1] == null ? Result.SUCCESS : Result.FAILED;
            }
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
