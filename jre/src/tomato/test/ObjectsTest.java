package tomato.test;

import java.util.Objects;

public class ObjectsTest {
    public static int test() {
        String value = new String("tomato");
        if (!Objects.equals(value, "tomato") || Objects.hashCode(null) != 0) return Result.FAILED;
        try {
            Objects.requireNonNull(null, "missing");
            return Result.FAILED;
        } catch (NullPointerException expected) {
            return "missing".equals(expected.getMessage()) ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
