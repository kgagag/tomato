package tomato.test;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

public class CollectionsTest {
    public static int test() {
        List<Integer> list = new ArrayList<>();
        Collections.addAll(list, 9, 2, 4, 2);
        Collections.sort(list);
        if (Collections.binarySearch(list, 4) != 2) return Result.FAILED;
        Collections.reverse(list);
        return list.get(0) == 9 && list.get(3) == 2 && Collections.frequency(list, 2) == 2
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
