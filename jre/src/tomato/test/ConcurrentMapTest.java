package tomato.test;

import java.util.Iterator;
import java.util.Map;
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

    public static int testEntry() {
        ConcurrentMap<String, Integer> map = new ConcurrentHashMap<>();
        map.put("a", 5);
        Iterator<Map.Entry<String, Integer>> it = map.entrySet().iterator();
        Map.Entry<String, Integer> entry = it.next();
        try {
            entry.setValue(null);
            return Result.FAILED;
        } catch (NullPointerException expected) {
            if (map.get("a") != 5 || entry.setValue(7) != 5 || map.get("a") != 7) return Result.FAILED;
        }
        it.remove();
        return map.isEmpty() ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Result.check("ConcurrentMapTest", testEntry(), "testEntry");
        Result.check("ConcurrentMapTest", test());
    }
}
