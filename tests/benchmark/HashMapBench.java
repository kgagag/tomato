import java.util.HashMap;

// A batch always processes the same 4096 distinct, already hashed String keys.
public class HashMapBench {
    private static final int N = 4096;

    static int put(HashMap<String, Integer> map, String[] keys, Integer[] values, Integer[] previous) {
        int errors = 0;
        for (int i = 0; i < keys.length; i++) {
            if (map.put(keys[i], values[i]) != previous[i]) errors++;
        }
        return errors;
    }

    static void measure(String name, String[] keys, Integer[] first, Integer[] second,
                        boolean presized, boolean overwrite) {
        Integer[] empty = new Integer[N];
        HashMap<String, Integer> map = new HashMap<>(N * 2);
        Integer[] previous = empty;
        if (overwrite) {
            if (put(map, keys, first, empty) != 0) throw new AssertionError(name);
            previous = first;
        }
        for (int sample = -1; sample < 7; sample++) {
            long duration = sample < 0 ? 350_000_000L : 20_000_000L;
            long elapsed = 0;
            int count = 0;
            do {
                if (!overwrite) map = presized ? new HashMap<>(N * 2) : new HashMap<>();
                Integer[] values = previous == first ? second : first;
                long start = System.nanoTime();
                int errors = put(map, keys, values, previous);
                elapsed += System.nanoTime() - start;
                if (errors != 0 || map.size() != N) throw new AssertionError(name);
                for (int i = 0; i < N; i++) {
                    if (map.get(keys[i]) != values[i]) throw new AssertionError(name + i);
                }
                if (overwrite) previous = values;
                count++;
            } while (elapsed < duration);
            if (sample >= 0) System.out.println(name + " " + elapsed + " " + count + " " + map.size());
        }
    }

    public static void main(String[] args) {
        if (args.length == 0) return;
        String[] keys = new String[N];
        Integer[] first = new Integer[N], second = new Integer[N];
        HashMap<String, Integer> map = new HashMap<>();
        for (int i = 0; i < N; i++) {
            keys[i] = "user-" + i;
            first[i] = i;
            second[i] = i + N;
            map.put(keys[i], first[i]);
        }
        if (args[0].equals("run") || args[0].equals("get")) {
            Compare.measure("get", () -> {
                int sum = 0;
                for (int i = 0; i < keys.length; i++) sum += map.get(keys[i]);
                return sum;
            });
        }
        if (args[0].equals("run") || args[0].equals("put_grow"))
            measure("put_grow", keys, first, second, false, false);
        if (args[0].equals("run") || args[0].equals("put_presized"))
            measure("put_presized", keys, first, second, true, false);
        if (args[0].equals("run") || args[0].equals("put_replace"))
            measure("put_replace", keys, first, second, true, true);
    }
}
