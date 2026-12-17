package tomato.test;

import java.util.ArrayList;

public class ArrayListCloneTest {
    public static int test() {
        ArrayList<Object> list = new ArrayList<>();
        list.add(new Object());
        ArrayList<?> copy = (ArrayList<?>) list.clone();
        if (copy == list || copy.get(0) != list.get(0)) return Result.FAILED;
        copy.clear();
        return copy.isEmpty() && list.size() == 1 && list.get(0) != null
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
