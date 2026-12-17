package tomato.test;

import java.util.HashSet;
import java.util.Set;

public class HashSetTest {
    public static int test() {
        Set<String> set = new HashSet<>();
        set.add("alpha");
        if (set.add(new String("alpha"))) return Result.FAILED;
        set.add(null);
        return set.size() == 2 && set.remove(null) && set.contains("alpha")
                && !set.contains(null) ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
