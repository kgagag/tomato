package tomato.test;

import java.lang.ref.SoftReference;
import java.lang.ref.WeakReference;
import java.lang.ref.ReferenceQueue;

public class ReferenceTest {
    public static int test() {
        Object value = new Object();
        ReferenceQueue<Object> queue = new ReferenceQueue<>();
        WeakReference<Object> weak = new WeakReference<>(value, queue);
        SoftReference<Object> soft = new SoftReference<>(value);
        if (weak.get() != value || soft.get() != value || queue.poll() != null) return Result.FAILED;
        weak.clear();
        if (weak.get() != null || !weak.enqueue() || !weak.isEnqueued()) return Result.FAILED;
        return queue.poll() == weak && !weak.isEnqueued() && !weak.enqueue()
                && soft.get() == value && !soft.enqueue() ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
