package tomato.test;

import java.util.PriorityQueue;

public class PriorityQueueTest {
    public static int test() {
        PriorityQueue<Integer> queue = new PriorityQueue<>();
        for (int n : new int[]{5, -3, 5, 1}) queue.offer(n);
        return queue.remove() == -3 && queue.poll() == 1 && queue.peek() == 5
                && queue.size() == 2 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
