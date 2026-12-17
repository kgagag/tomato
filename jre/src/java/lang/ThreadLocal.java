package java.lang;

import java.util.function.Supplier;

// 按 ThreadLocal 对象身份查找，线程退出时整体释放引用。
public class ThreadLocal<T> {
    static final class Entry {
        final ThreadLocal<?> key;
        Object value;
        Entry next;

        Entry(ThreadLocal<?> key, Object value, Entry next) {
            this.key = key;
            this.value = value;
            this.next = next;
        }
    }

    protected T initialValue() {
        return null;
    }

    public static <S> ThreadLocal<S> withInitial(final Supplier<? extends S> supplier) {
        if (supplier == null) throw new NullPointerException();
        return new ThreadLocal<S>() {
            protected S initialValue() {
                return supplier.get();
            }
        };
    }

    @SuppressWarnings("unchecked")
    public T get() {
        for (Entry e = Thread.currentThread().locals; e != null; e = e.next) {
            if (e.key == this) return (T) e.value;
        }
        T value = initialValue();
        store(value);
        return value;
    }

    public void set(T value) { store(value); }

    private void store(T value) {
        Thread t = Thread.currentThread();
        for (Entry e = t.locals; e != null; e = e.next) {
            if (e.key == this) {
                e.value = value;
                return;
            }
        }
        t.locals = new Entry(this, value, t.locals);
    }

    public void remove() {
        Thread t = Thread.currentThread();
        Entry prev = null;
        for (Entry e = t.locals; e != null; e = e.next) {
            if (e.key == this) {
                if (prev == null) t.locals = e.next;
                else prev.next = e.next;
                return;
            }
            prev = e;
        }
    }
}
