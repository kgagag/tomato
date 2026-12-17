package tomato.test;

import java.util.HashMap;
import java.util.Map;

public class HashMapTest {
    public static int test() {
        Map<String, Integer> map = new HashMap<>();
        // 两个字符串的 hashCode 相同，更新一个键不能覆盖另一个。
        map.put("FB", 1);
        map.put("Ea", 2);
        map.put(null, 3);
        Integer previous = map.put(new String("FB"), 4);
        return previous == 1 && map.remove("Ea") == 2 && map.get("FB") == 4
                && map.get(null) == 3 && map.size() == 2 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
