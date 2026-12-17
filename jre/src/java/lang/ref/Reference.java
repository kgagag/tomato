package java.lang.ref;

// 显式入队使用 rt.jar 中的 ReferenceQueue。
public abstract class Reference<T> {
    private T referent;
    ReferenceQueue<? super T> queue;
    Reference<?> next;

    Reference(T value) {
        this(value, null);
    }

    Reference(T value, ReferenceQueue<? super T> queue) {
        referent = value;
        this.queue = queue == null ? ReferenceQueue.NULL : queue;
    }

    public T get() {
        return referent;
    }

    public void clear() {
        referent = null;
    }

    public boolean isEnqueued() {
        return queue == ReferenceQueue.ENQUEUED;
    }

    public boolean enqueue() {
        return queue.enqueue(this);
    }
}
