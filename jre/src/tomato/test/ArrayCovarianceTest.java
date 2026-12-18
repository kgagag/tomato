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

    public static int testArrayRanks() {
        Object matrix = new int[1][2];
        if (!(matrix instanceof Object[]) || !(matrix instanceof Cloneable[])
                || !(matrix instanceof java.io.Serializable[]) || matrix instanceof Object[][]
                || matrix instanceof long[][] || !int[][].class.isInstance(matrix)) return Result.FAILED;
        Object[] rows = (Object[]) matrix;
        rows[0] = new int[]{42};
        try {
            rows[0] = new int[1][1];
            return Result.FAILED;
        } catch (ArrayStoreException expected) {
            return ((int[][]) matrix)[0][0] == 42 ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static int testArrayCasts() {
        Object matrix = new String[1][1];
        CharSequence[][] text = (CharSequence[][]) matrix;
        text[0][0] = "ok";
        if (!(matrix instanceof Object[][]) || matrix instanceof String[][][]
                || !CharSequence[][].class.isInstance(matrix)) return Result.FAILED;
        try {
            Integer[][] invalid = (Integer[][]) matrix;
            return Result.FAILED;
        } catch (ClassCastException expected) {
            return "ok".equals(((String[][]) matrix)[0][0]) ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static void main(String[] args) {
        Result.check("ArrayCovarianceTest", test());
        Result.check("ArrayCovarianceTest", testArrayRanks(), "testArrayRanks");
        Result.check("ArrayCovarianceTest", testArrayCasts(), "testArrayCasts");
    }
}
