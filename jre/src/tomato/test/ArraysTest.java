package tomato.test;

import java.util.Arrays;

public class ArraysTest {
    public static int test() {
        int[] numbers = {7, -2, 0, 5, 7};
        Arrays.sort(numbers);
        int[] slice = Arrays.copyOfRange(numbers, 1, 4);
        Arrays.fill(numbers, 1, 3, 42);
        return Arrays.equals(slice, new int[]{0, 5, 7}) && Arrays.binarySearch(slice, 5) == 1
                && numbers[1] == 42 && numbers[3] == 7 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
