// A small chained map. The JDK comparison uses the same String keys.
// Each row exercises 4096 operations. Timings are independent, not additive.
public class HashMapStages {
    static final int N = 4096;
    static final int CAPACITY = 2 * N;

    static final class Node {
        final int hash;
        final Object key;
        Object value;
        Node next;

        Node(int hash, Object key, Object value, Node next) {
            this.hash = hash;
            this.key = key;
            this.value = value;
            this.next = next;
        }
    }

    static int spread(Object key) {
        int h = key == null ? 0 : key.hashCode();
        return h ^ (h >>> 16);
    }

    static final class MiniMap {
        Node[] table;
        int size;

        MiniMap(int capacity) {
            table = new Node[capacity];
        }

        Node find(int hash, Object key) {
            for (Node n = table[hash & (table.length - 1)]; n != null; n = n.next) {
                if (n.hash == hash && (n.key == key || (key != null && key.equals(n.key))))
                    return n;
            }
            return null;
        }

        Object get(Object key) {
            Node n = find(spread(key), key);
            return n == null ? null : n.value;
        }

        Object put(Object key, Object value) {
            int hash = spread(key);
            Node n = find(hash, key);
            if (n != null) {
                Object previous = n.value;
                n.value = value;
                return previous;
            }
            int index = hash & (table.length - 1);
            table[index] = new Node(hash, key, value, table[index]);
            if (++size > table.length * 3 / 4) grow();
            return null;
        }

        void grow() {
            Node[] bigger = new Node[table.length * 2];
            for (Node n : table) {
                while (n != null) {
                    Node next = n.next;
                    int index = n.hash & (bigger.length - 1);
                    n.next = bigger[index];
                    bigger[index] = n;
                    n = next;
                }
            }
            table = bigger;
        }
    }

    static void measureWrites(String name, String[] keys, Integer[] first, Integer[] second,
                              int capacity, MiniMap existing) {
        Integer[] previous = existing == null ? new Integer[N] : first;
        for (int sample = -1; sample < 7; sample++) {
            long elapsed = 0;
            int count = 0;
            do {
                MiniMap map = existing == null ? new MiniMap(capacity) : existing;
                Integer[] values = previous == first ? second : first;
                long start = System.nanoTime();
                int errors = 0;
                for (int i = 0; i < N; i++) {
                    if (map.put(keys[i], values[i]) != previous[i]) errors++;
                }
                elapsed += System.nanoTime() - start;
                if (errors != 0 || map.size != N) throw new AssertionError(name);
                for (int i = 0; i < N; i++) {
                    if (map.get(keys[i]) != values[i]) throw new AssertionError(name + i);
                }
                if (existing != null) previous = values;
                count++;
            } while (elapsed < (sample < 0 ? 350_000_000L : 20_000_000L));
            if (sample >= 0) System.out.println(name + " " + elapsed + " " + count + " " + N);
        }
    }

    // One-character String hashes equal their UTF-16 units. With 8192 buckets,
    // these strides give exactly 1, 2 and 4 nodes per occupied bucket.
    static void measureChain(int length) {
        String[] keys = new String[N];
        java.util.HashMap<String, Integer> map = new java.util.HashMap<>(CAPACITY);
        MiniMap mini = new MiniMap(CAPACITY);
        int[] hashes = new int[N];
        for (int i = 0; i < N; i++) {
            keys[i] = String.valueOf((char) (1 + i * 2 * length));
            hashes[i] = spread(keys[i]);
            Integer value = i;
            map.put(keys[i], value);
            mini.put(keys[i], value);
        }
        for (int i = 0; i < N; i++) {
            Node n = mini.find(hashes[i], keys[i]);
            if (n == null || n.key != keys[i] || n.value != map.get(keys[i])) throw new AssertionError(i);
        }
        Compare.measure("walk_chain_" + length, () -> {
            int sum = 0;
            for (int i = 0; i < N; i++)
                if (mini.find(hashes[i], keys[i]) != null) sum++;
            return sum;
        });
        Compare.measure("mini_chain_" + length, () -> {
            int sum = 0;
            for (String key : keys) sum += (Integer) mini.get(key);
            return sum;
        });
        Compare.measure("jdk_chain_" + length, () -> {
            int sum = 0;
            for (String key : keys) sum += map.get(key);
            return sum;
        });
    }

    public static void main(String[] args) {
        if (args.length == 0) return;
        String[] keys = new String[N], equal = new String[N];
        Integer[] first = new Integer[N], second = new Integer[N];
        int[] hashes = new int[N];
        Node[] nodes = new Node[N];
        MiniMap map = new MiniMap(CAPACITY);
        for (int i = 0; i < N; i++) {
            keys[i] = "user-" + i;
            hashes[i] = spread(keys[i]);
            equal[i] = new String(keys[i].toCharArray());
            equal[i].hashCode();
            first[i] = i;
            second[i] = i + N;
            map.put(keys[i], first[i]);
            nodes[i] = map.find(hashes[i], keys[i]);
        }
        Node[] table = map.table;
        Compare.measure("cached_hash", () -> {
            int sum = 0;
            for (String key : keys) sum += key.hashCode();
            return sum;
        });
        Compare.measure("spread", () -> {
            int sum = 0;
            for (String key : keys) sum += spread(key);
            return sum;
        });
        Compare.measure("bucket_index", () -> {
            int sum = 0;
            for (int hash : hashes) sum += hash & (table.length - 1);
            return sum;
        });
        Compare.measure("bucket_read", () -> {
            int sum = 0;
            for (int hash : hashes) if (table[hash & (table.length - 1)] != null) sum++;
            return sum;
        });
        Compare.measure("node_match", () -> {
            int sum = 0;
            for (int i = 0; i < N; i++)
                if (nodes[i].hash == hashes[i] && nodes[i].key == keys[i]) sum++;
            return sum;
        });
        Compare.measure("walk_chain", () -> {
            int sum = 0;
            for (int i = 0; i < N; i++)
                if (map.find(hashes[i], keys[i]) != null) sum++;
            return sum;
        });
        Compare.measure("mini_get", () -> {
            int sum = 0;
            for (String key : keys) sum += (Integer) map.get(key);
            return sum;
        });
        Compare.measure("mini_get_equal", () -> {
            int sum = 0;
            for (String key : equal) sum += (Integer) map.get(key);
            return sum;
        });
        // Compare the same equal-but-distinct keys against the real library.
        java.util.HashMap<String, Integer> standard = new java.util.HashMap<>(CAPACITY);
        for (int i = 0; i < N; i++) standard.put(keys[i], first[i]);
        Compare.measure("jdk_get_equal", () -> {
            int sum = 0;
            for (String key : equal) sum += standard.get(key);
            return sum;
        });
        Compare.measure("new_node", () -> {
            for (int i = 0; i < N; i++) nodes[i] = new Node(hashes[i], keys[i], first[i], null);
            return nodes[N - 1].hash;
        });
        for (int i = 0; i < N; i++) {
            if (nodes[i].key != keys[i] || nodes[i].value != first[i] ||
                nodes[i].hash != hashes[i] || nodes[i].next != null ||
                map.get(equal[i]) != first[i] || standard.get(equal[i]) != first[i]) throw new AssertionError(i);
        }
        measureWrites("mini_insert", keys, first, second, CAPACITY, null);
        measureWrites("mini_grow", keys, first, second, 16, null);
        measureWrites("mini_replace", keys, first, second, CAPACITY, map);
        measureChain(1);
        measureChain(2);
        measureChain(4);
    }
}
