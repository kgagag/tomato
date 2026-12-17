package tomato.test;

public class ArrayFieldNullTest {
    private int[] values;

    public static int test() {
        ArrayFieldNullTest holder = new ArrayFieldNullTest();
        int[] original = {11};
        holder.values = original;
        if (holder.values != original) return Result.FAILED;

        holder.values = null;
        if (holder.values != null || original[0] != 11) return Result.FAILED;

        holder.values = new int[]{22};
        return holder.values[0] == 22 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
