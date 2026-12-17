package tomato.test;

import java.util.UUID;

public class UUIDTest {
    public static int test() {
        String text = "123e4567-e89b-12d3-a456-426614174000";
        UUID id = UUID.fromString(text);
        return id.toString().equals(text) && id.version() == 1 && id.variant() == 2
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
