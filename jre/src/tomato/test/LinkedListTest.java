package tomato.test;

import java.util.LinkedList;

public class LinkedListTest {
    public static int test() {
        LinkedList<Integer> list = new LinkedList<>();
        list.addFirst(2);
        list.addLast(3);
        list.push(1);
        return list.pop() == 1 && list.pollLast() == 3 && list.peekFirst() == 2
                && list.size() == 1 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
