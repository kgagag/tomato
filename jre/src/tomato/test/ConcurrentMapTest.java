package tomato.test;

import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ConcurrentMap;

public class ConcurrentMapTest {
    public static int test() {
        ConcurrentMap<String, Integer> m = new ConcurrentHashMap<>();
        if (m.putIfAbsent("a", 5) != null || m.putIfAbsent("a", 6) != 5
                || !m.replace("a", 5, 7) || m.remove("a", 6)
                || !m.remove("a", 7) || !m.isEmpty()) return Result.FAILED;
        try {
            m.put("a", null);
            return Result.FAILED;
        } catch (NullPointerException expected) {
            return Result.SUCCESS;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
