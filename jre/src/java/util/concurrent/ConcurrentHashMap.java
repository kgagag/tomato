package java.util.concurrent;

import java.util.AbstractMap;
import java.util.AbstractSet;
import java.util.Iterator;
import java.util.HashMap;
import java.util.Map;
import java.util.Objects;
import java.util.Set;

// 供单线程缓存使用，暂不提供并发保证。
public class ConcurrentHashMap<K, V> extends AbstractMap<K, V> implements ConcurrentMap<K, V> {
    private final HashMap<K, V> entries;

    public ConcurrentHashMap() { this(16); }
    public ConcurrentHashMap(int size) { this(size, 0.75f); }
    public ConcurrentHashMap(int size, float load) { this(size, load, 1); }

    public ConcurrentHashMap(int size, float load, int concurrency) {
        if (concurrency < 1) throw new IllegalArgumentException();
        entries = new HashMap<>(size, load);
    }

    public ConcurrentHashMap(Map<? extends K, ? extends V> map) {
        this(map.size());
        putAll(map);
    }

    public V get(Object key) { return entries.get(Objects.requireNonNull(key)); }
    public boolean containsKey(Object key) { return get(key) != null; }
    public boolean containsValue(Object value) { return entries.containsValue(Objects.requireNonNull(value)); }
    public V put(K key, V value) { return entries.put(Objects.requireNonNull(key), Objects.requireNonNull(value)); }
    public V remove(Object key) { return entries.remove(Objects.requireNonNull(key)); }
    public void clear() { entries.clear(); }
    public int size() { return entries.size(); }
    // 不能直接暴露 HashMap.Entry，否则 setValue(null) 会绕过 put 的非空检查。
    public Set<Map.Entry<K, V>> entrySet() {
        return new AbstractSet<Map.Entry<K, V>>() {
            public int size() { return entries.size(); }
            public void clear() { entries.clear(); }

            public Iterator<Map.Entry<K, V>> iterator() {
                Iterator<Map.Entry<K, V>> it = entries.entrySet().iterator();
                return new Iterator<Map.Entry<K, V>>() {
                    public boolean hasNext() { return it.hasNext(); }
                    public void remove() { it.remove(); }
                    public Map.Entry<K, V> next() { return new CheckedEntry<>(it.next()); }
                };
            }
        };
    }

    private static final class CheckedEntry<K, V> implements Map.Entry<K, V> {
        private final Map.Entry<K, V> entry;
        CheckedEntry(Map.Entry<K, V> entry) { this.entry = entry; }
        public K getKey() { return entry.getKey(); }
        public V getValue() { return entry.getValue(); }
        public V setValue(V value) { return entry.setValue(Objects.requireNonNull(value)); }
        public boolean equals(Object other) { return entry.equals(other); }
        public int hashCode() { return entry.hashCode(); }
        public String toString() { return entry.toString(); }
    }

    public V putIfAbsent(K key, V value) {
        return entries.putIfAbsent(Objects.requireNonNull(key), Objects.requireNonNull(value));
    }

    public boolean remove(Object key, Object value) {
        Objects.requireNonNull(key);
        return value != null && entries.remove(key, value);
    }

    public V replace(K key, V value) {
        return entries.replace(Objects.requireNonNull(key), Objects.requireNonNull(value));
    }

    public boolean replace(K key, V oldValue, V newValue) {
        return entries.replace(Objects.requireNonNull(key), Objects.requireNonNull(oldValue),
                Objects.requireNonNull(newValue));
    }
}
