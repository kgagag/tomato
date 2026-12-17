package tomato.test;

public class ArrayCloneTest {
    public static int test() {
        double[] values = {-0.0, 3.5};
        double[] copy = values.clone();
        copy[1] = 7;
        if (values[1] != 3.5 || Double.doubleToRawLongBits(copy[0]) != Long.MIN_VALUE) {
            return Result.FAILED;
        }
        int[][] rows = {{1}, {2}};
        int[][] outer = rows.clone();
        outer[0][0] = 7;
        outer[1] = null;
        Object[] words = new String[]{"ok", null};
        Object[] duplicate = words.clone();
        return rows[0][0] == 7 && rows[1][0] == 2 && duplicate instanceof String[]
                && duplicate != words && duplicate[0] == words[0] && duplicate[1] == null
                && new byte[0].clone().length == 0 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
