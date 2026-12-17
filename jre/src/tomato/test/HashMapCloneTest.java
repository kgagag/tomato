package tomato.test;

import java.util.HashMap;

public class HashMapCloneTest {
    public static int test() {
        HashMap<String, Object> map = new HashMap<>();
        map.put("tomato", new Object());
        map.put(null, "null key");
        HashMap<?, ?> copy = (HashMap<?, ?>) map.clone();
        if (copy == map || copy.get("tomato") != map.get("tomato")) return Result.FAILED;
        copy.remove(null);
        return copy.size() == 1 && map.size() == 2 && "null key".equals(map.get(null))
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
