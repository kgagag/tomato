package java.lang;

import java.util.function.Supplier;

// Tomato 只有一个执行线程，直接在每个 ThreadLocal 中保存这个线程的值。
public class ThreadLocal<T> {
    private boolean initialized;
    private T value;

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

    public T get() {
        if (!initialized) {
            value = initialValue();
            initialized = true;
        }
        return value;
    }

    public void set(T value) {
        this.value = value;
        initialized = true;
    }

    public void remove() {
        value = null;
        initialized = false;
    }
}
