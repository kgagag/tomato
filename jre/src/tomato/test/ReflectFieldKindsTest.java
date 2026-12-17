package tomato.test;

import java.lang.reflect.Field;

public class ReflectFieldKindsTest {
    static class Box {
        private static long number;
        private String text;
    }

    public static int test() {
        try {
            Field number = Box.class.getDeclaredField("number");
            number.setAccessible(true);
            number.setInt(null, -42);
            if (number.getLong(null) != -42) return Result.FAILED;
            Field text = Box.class.getDeclaredField("text");
            text.setAccessible(true);
            Box box = new Box();
            text.set(box, "value");
            if (!"value".equals(text.get(box))) return Result.FAILED;
            text.set(box, null);
            try {
                text.set(box, 3);
                return Result.FAILED;
            } catch (IllegalArgumentException expected) {
                return text.get(box) == null ? Result.SUCCESS : Result.FAILED;
            }
        } catch (ReflectiveOperationException failure) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
