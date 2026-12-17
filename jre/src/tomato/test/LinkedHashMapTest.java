package tomato.test;

import java.util.Iterator;
import java.util.LinkedHashMap;

public class LinkedHashMapTest {
    public static int test() {
        LinkedHashMap<String, Integer> map = new LinkedHashMap<>(4, 0.75f, true);
        map.put("a", 1);
        map.put("b", 2);
        map.put("c", 3);
        map.get("a");
        Iterator<String> keys = map.keySet().iterator();
        return keys.next().equals("b") && keys.next().equals("c") && keys.next().equals("a")
                && !keys.hasNext() ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
