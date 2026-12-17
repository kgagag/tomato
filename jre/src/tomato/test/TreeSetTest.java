package tomato.test;

import java.util.TreeSet;

public class TreeSetTest {
    public static int test() {
        TreeSet<Integer> set = new TreeSet<>();
        set.add(7);
        set.add(2);
        set.add(7);
        set.add(5);
        return set.size() == 3 && set.pollFirst() == 2 && set.lower(7) == 5
                && set.ceiling(6) == 7 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
