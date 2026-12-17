package tomato.test;

import java.util.Optional;

public class OptionalTest {
    public static int test() {
        Optional<String> value = Optional.of("tomato");
        Optional<String> empty = Optional.ofNullable(null);
        return value.isPresent() && value.get().equals("tomato")
                && !empty.isPresent() && empty.orElse("none").equals("none")
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
