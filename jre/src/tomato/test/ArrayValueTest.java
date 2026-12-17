package tomato.test;

public class ArrayValueTest {
    private char unit;

    public static int testFloatArray() {
        float[] values = {-1.25f, -0.0f, Float.NaN};
        return values[0] == -1.25f && 1.0f / values[1] == Float.NEGATIVE_INFINITY
                && values[2] != values[2] ? Result.SUCCESS : Result.FAILED;
    }

    public static int testDoubleArray() {
        double[] values = {2.75, -0.0, Double.POSITIVE_INFINITY};
        return values[0] == 2.75 && 1.0 / values[1] == Double.NEGATIVE_INFINITY
                && values[2] == Double.POSITIVE_INFINITY ? Result.SUCCESS : Result.FAILED;
    }

    public static int testCharArray() {
        char[] units = {0x8000, 0xd83d, 0xde00, 0xffff};
        return units[0] == 32768 && units[1] == 55357 && units[2] == 56832
                && units[3] == 65535 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testCharField() {
        int n = -1;
        char c = (char) n;
        ArrayValueTest holder = new ArrayValueTest();
        holder.unit = c;
        return c == 65535 && holder.unit == 65535 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (testFloatArray() != Result.SUCCESS) throw new AssertionError("testFloatArray");
        if (testDoubleArray() != Result.SUCCESS) throw new AssertionError("testDoubleArray");
        if (testCharArray() != Result.SUCCESS) throw new AssertionError("testCharArray");
        if (testCharField() != Result.SUCCESS) throw new AssertionError("testCharField");
    }
}
