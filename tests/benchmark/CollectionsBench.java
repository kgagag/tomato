import java.util.*;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.function.Consumer;
import java.util.function.Supplier;
import java.util.function.ToIntFunction;

// Run one implementation per process so each interface call sees a single receiver type.
public class CollectionsBench {
    static final int N = 4096;
    final Integer[] keys = new Integer[N];
    final Integer[] values = new Integer[N];

    CollectionsBench() {
        for (int i = 0; i < N; i++) {
            keys[i] = i;
            values[i] = N + i;
        }
        Collections.shuffle(Arrays.asList(keys), new Random(42));
    }

    // Include growth, but keep construction and full readback outside the timed interval.
    static <T> void insert(String name, Supplier<T> create, Consumer<T> fill, ToIntFunction<T> verify) {
        for (int sample = -1; sample < 7; sample++) {
            long duration = sample < 0 ? 350_000_000L : 20_000_000L;
            long elapsed = 0;
            int count = 0, matches;
            do {
                T target = create.get();
                long start = System.nanoTime();
                fill.accept(target);
                elapsed += System.nanoTime() - start;
                matches = verify.applyAsInt(target);
                if (matches != N) throw new AssertionError(name);
                count++;
            } while (elapsed < duration);
            if (sample >= 0) System.out.println(name + " " + elapsed + " " + count + " " + matches);
        }
    }

    void list(String name, Supplier<List<Integer>> create) {
        insert(name + ".add", create, list -> {
            for (Integer key : keys) list.add(key);
        }, list -> {
            int i = 0;
            for (Integer key : list) if (key != keys[i++]) throw new AssertionError(name);
            return i;
        });

        List<Integer> list = create.get();
        for (Integer key : keys) list.add(key);
        Compare.measure(name + ".iterate", () -> {
            int hash = 1;
            for (int key : list) hash = 31 * hash + key;
            return hash;
        });
        if (list instanceof RandomAccess) {
            Compare.measure(name + ".get", () -> {
                int hash = 1;
                for (int index : keys) hash = 31 * hash + list.get(index);
                return hash;
            });
        }
    }

    void set(String name, Supplier<Set<Integer>> create) {
        insert(name + ".add", create, set -> {
            for (Integer key : keys) set.add(key);
        }, set -> {
            for (Integer key : keys) if (!set.contains(key)) throw new AssertionError(name);
            return set.size();
        });

        Set<Integer> set = create.get();
        for (Integer key : keys) set.add(key);
        Compare.measure(name + ".contains", () -> {
            int hits = 0;
            for (int i = 0; i < N; i++) {
                if (set.contains((i & 1) == 0 ? keys[i] : values[i])) hits++;
            }
            return hits;
        });
    }

    void map(String name, Supplier<Map<Integer, Integer>> create) {
        insert(name + ".put", create, map -> {
            for (int i = 0; i < N; i++) map.put(keys[i], values[i]);
        }, map -> {
            for (int i = 0; i < N; i++) if (map.get(keys[i]) != values[i]) throw new AssertionError(name);
            return map.size();
        });

        Map<Integer, Integer> map = create.get();
        for (int i = 0; i < N; i++) map.put(keys[i], values[i]);
        Compare.measure(name + ".get", () -> {
            int hash = 1;
            for (Integer key : keys) hash = 31 * hash + map.get(key);
            return hash;
        });
        Compare.measure(name + ".overwrite", () -> {
            Integer[] old = map.get(keys[0]) == values[0] ? values : keys;
            Integer[] next = old == values ? keys : values;
            int matches = 0;
            for (int i = 0; i < N; i++) {
                if (map.put(keys[i], next[i]) == old[i]) matches++;
            }
            if (matches != N) throw new AssertionError(name);
            return matches;
        });
    }

    void queue(String name, Queue<Integer> queue) {
        Compare.measure(name + ".offer_poll", () -> {
            for (Integer key : keys) queue.offer(key);
            int hash = 1;
            for (int i = 0; i < N; i++) hash = 31 * hash + queue.poll();
            if (!queue.isEmpty()) throw new AssertionError(name);
            return hash;
        });
    }

    public static void main(String[] args) {
        if (args.length == 0) return;
        CollectionsBench bench = new CollectionsBench();
        String name = args[0];
        switch (name) {
            case "ArrayList": bench.list(name, ArrayList::new); break;
            case "LinkedList":
                bench.list(name, LinkedList::new);
                bench.queue(name, new LinkedList<>());
                break;
            case "Vector": bench.list(name, Vector::new); break;
            case "HashSet": bench.set(name, HashSet::new); break;
            case "LinkedHashSet": bench.set(name, LinkedHashSet::new); break;
            case "TreeSet": bench.set(name, TreeSet::new); break;
            case "HashMap": bench.map(name, HashMap::new); break;
            case "LinkedHashMap": bench.map(name, LinkedHashMap::new); break;
            case "TreeMap": bench.map(name, TreeMap::new); break;
            case "Hashtable": bench.map(name, Hashtable::new); break;
            case "ConcurrentHashMap": bench.map(name, ConcurrentHashMap::new); break;
            case "ArrayDeque": bench.queue(name, new ArrayDeque<>()); break;
            case "PriorityQueue": bench.queue(name, new PriorityQueue<>()); break;
            case "ConcurrentLinkedQueue": bench.queue(name, new ConcurrentLinkedQueue<>()); break;
            default: throw new IllegalArgumentException(name);
        }
    }
}
