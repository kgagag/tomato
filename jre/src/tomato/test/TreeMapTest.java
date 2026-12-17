package tomato.test;

import java.util.TreeMap;

public class TreeMapTest {
    public static int test() {
        TreeMap<Integer, String> map = new TreeMap<>();
        map.put(5, "five");
        map.put(1, "one");
        map.put(9, "nine");
        map.put(3, "three");
        return map.firstKey() == 1 && map.lastKey() == 9 && map.floorKey(4) == 3
                && map.higherKey(5) == 9 && map.subMap(1, 5).size() == 2
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
