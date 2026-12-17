package tomato.test;

public class ArrayAllocationTest {
    public static int testLargePrimitiveArray() {
        try {
            long[] values = new long[Integer.MAX_VALUE];
            return Result.FAILED;
        } catch (OutOfMemoryError expected) {
            long[] small = new long[]{123L};
            return small[0] == 123L ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static int testLargeReferenceArray() {
        try {
            Object[] objects = new Object[Integer.MAX_VALUE];
            return Result.FAILED;
        } catch (OutOfMemoryError expected) {
            return Result.SUCCESS;
        }
    }

    public static void main(String[] args) {
        Result.check("ArrayAllocationTest", testLargePrimitiveArray(), "testLargePrimitiveArray");
        Result.check("ArrayAllocationTest", testLargeReferenceArray(), "testLargeReferenceArray");
    }
}
