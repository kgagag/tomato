package tomato.test;

import java.util.ArrayDeque;
import java.util.Deque;

public class ArrayDequeTest {
    public static int test() {
        Deque<Integer> queue = new ArrayDeque<>(2);
        for (int i = 0; i < 20; i++) queue.offerLast(i);
        for (int i = 0; i < 12; i++) {
            if (queue.removeFirst() != i) return Result.FAILED;
        }
        queue.addFirst(-1);
        return queue.pop() == -1 && queue.peek() == 12 && queue.pollLast() == 19
                && queue.size() == 7 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
