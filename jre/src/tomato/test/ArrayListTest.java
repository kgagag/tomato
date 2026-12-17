package tomato.test;

import java.util.ArrayList;
import java.util.List;

public class ArrayListTest {
    public static int test() {
        List<String> list = new ArrayList<>();
        list.add("A");
        list.add("C");
        list.add(1, "B");
        String previous = list.set(2, "D");
        list.remove(0);
        return previous.equals("C") && list.size() == 2 && list.get(0).equals("B")
                && list.indexOf("D") == 1 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
