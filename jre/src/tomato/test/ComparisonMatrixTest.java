package tomato.test;

public class ComparisonMatrixTest {
    // 每个输入对执行六种关系运算。按位记录结果，NaN 只有 != 成立。
    private static int compare(int a, int b) {
        return (a < b ? 1 : 0) | (a <= b ? 2 : 0) | (a == b ? 4 : 0)
                | (a != b ? 8 : 0) | (a > b ? 16 : 0) | (a >= b ? 32 : 0);
    }

    private static int compare(long a, long b) {
        return (a < b ? 1 : 0) | (a <= b ? 2 : 0) | (a == b ? 4 : 0)
                | (a != b ? 8 : 0) | (a > b ? 16 : 0) | (a >= b ? 32 : 0);
    }

    private static int compare(float a, float b) {
        return (a < b ? 1 : 0) | (a <= b ? 2 : 0) | (a == b ? 4 : 0)
                | (a != b ? 8 : 0) | (a > b ? 16 : 0) | (a >= b ? 32 : 0);
    }

    private static int compare(double a, double b) {
        return (a < b ? 1 : 0) | (a <= b ? 2 : 0) | (a == b ? 4 : 0)
                | (a != b ? 8 : 0) | (a > b ? 16 : 0) | (a >= b ? 32 : 0);
    }

    private static int check(String type, int i, int j, int actual, int[] ranks, boolean trace) {
        // 用已知的排序位置给出预期。两个零同序，-1 表示无序。
        int left = ranks[i], right = ranks[j];
        int expected = left == -1 || right == -1 ? 8
                : left < right ? 11 : left == right ? 38 : 56;
        if (trace || actual != expected) {
            StringHelper.print20240503("@@cmp/" + type + "/" + i + "/" + j + "=" + actual);
        }
        int result = actual == expected ? Result.SUCCESS : Result.FAILED;
        return Result.report("ComparisonMatrixTest", result);
    }

    private static void run(boolean trace) {
        int[] ints = {Integer.MIN_VALUE, -65536, -1, 0, 1, 16777216, 16777217, Integer.MAX_VALUE};
        long[] longs = {Long.MIN_VALUE, -4294967296L, -1, 0, 1, 9007199254740992L,
                9007199254740993L, Long.MAX_VALUE};
        int[] integerRanks = {0, 1, 2, 3, 4, 5, 6, 7};
        for (int i = 0; i < ints.length; i++) {
            for (int j = 0; j < ints.length; j++) {
                check("int", i, j, compare(ints[i], ints[j]), integerRanks, trace);
                check("long", i, j, compare(longs[i], longs[j]), integerRanks, trace);
            }
        }

        float[] floats = {Float.NEGATIVE_INFINITY, -Float.MAX_VALUE, -1, -Float.MIN_VALUE,
                -0.0f, 0.0f, Float.MIN_VALUE, Float.MAX_VALUE, Float.POSITIVE_INFINITY, Float.NaN};
        double[] doubles = {Double.NEGATIVE_INFINITY, -Double.MAX_VALUE, -1, -Double.MIN_VALUE,
                -0.0, 0.0, Double.MIN_VALUE, Double.MAX_VALUE, Double.POSITIVE_INFINITY, Double.NaN};
        int[] floatingRanks = {0, 1, 2, 3, 4, 4, 5, 6, 7, -1};
        for (int i = 0; i < floats.length; i++) {
            for (int j = 0; j < floats.length; j++) {
                check("float", i, j, compare(floats[i], floats[j]), floatingRanks, trace);
                check("double", i, j, compare(doubles[i], doubles[j]), floatingRanks, trace);
            }
        }
    }

    public static void test() {
        run(false);
    }

    public static void main(String[] args) {
        run(true);
    }
}
