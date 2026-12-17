package java.util.concurrent;

import java.util.AbstractMap;
import java.util.HashMap;
import java.util.Map;
import java.util.Objects;
import java.util.Set;

// 单线程 Tomato 中供 JDK 和 Gson 的缓存使用。不提供多线程同步或并行遍历。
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
    public Set<Map.Entry<K, V>> entrySet() { return entries.entrySet(); }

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
