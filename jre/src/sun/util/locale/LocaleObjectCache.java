package sun.util.locale;

import java.util.HashMap;

// Tomato 单线程运行且没有 GC，区域设置缓存直接保存强引用。
public abstract class LocaleObjectCache<K, V> {
    private final HashMap<K, V> entries;

    public LocaleObjectCache() {
        this(16, 0.75f, 1);
    }

    public LocaleObjectCache(int capacity, float loadFactor, int concurrencyLevel) {
        entries = new HashMap<>(capacity, loadFactor);
    }

    public V get(K key) {
        V value = entries.get(key);
        if (value != null) return value;
        K normalized = normalizeKey(key);
        if (normalized == null) return null;
        value = createObject(normalized);
        if (value == null) return null;
        V previous = entries.putIfAbsent(normalized, value);
        return previous == null ? value : previous;
    }

    protected V put(K key, V value) {
        return entries.put(key, value);
    }

    protected abstract V createObject(K key);

    protected K normalizeKey(K key) {
        return key;
    }
}
