package tomato.test;

public class FloatingBitsTest {
    public static int testFloatBits() {
        int bits = Float.floatToRawIntBits(-0.0f);
        return bits == Integer.MIN_VALUE && Float.floatToRawIntBits(Float.intBitsToFloat(7)) == 7
                && Float.floatToRawIntBits(Float.intBitsToFloat(0x7fc01234)) == 0x7fc01234
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testDoubleBits() {
        long bits = Double.doubleToRawLongBits(-0.0);
        long payload = 0x7ff8000000000001L;
        return bits == Long.MIN_VALUE && Double.doubleToRawLongBits(Double.longBitsToDouble(payload)) == payload
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (testFloatBits() != Result.SUCCESS) throw new AssertionError("testFloatBits");
        if (testDoubleBits() != Result.SUCCESS) throw new AssertionError("testDoubleBits");
    }
}
