import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.Random;

// Jikes RVM 接受 Java 6 字节码。避免 Compare 里的 Lambda 和 IntSupplier。
public final class JikesBench {
    private static volatile int seed = 1;
    private static volatile int sink;
    private final int[] numbers = new int[65536];
    private final int[] copy = new int[numbers.length];
    private final int[] unsorted = new int[2048];
    private final Benchmark.Box[] boxes = new Benchmark.Box[10000];
    private final ArrayList<Benchmark.Box> list = new ArrayList<Benchmark.Box>();
    private final String[] keys = new String[4096];
    private final Integer[] values = new Integer[keys.length];
    private final HashMap<String, Integer> map = new HashMap<String, Integer>(8192);
    private HashMap<String, Integer> inserted;

    private JikesBench() {
        Random random = new Random(42);
        for (int i = 0; i < numbers.length; i++) numbers[i] = random.nextInt();
        System.arraycopy(numbers, 0, unsorted, 0, unsorted.length);
        for (int i = 0; i < keys.length; i++) {
            keys[i] = "user-" + i;
            values[i] = Integer.valueOf(i);
            map.put(keys[i], values[i]);
            list.add(new Benchmark.Box(i));
        }
    }

    private static int fib(int n) {
        return n < 2 ? n : fib(n - 1) + fib(n - 2);
    }

    private int arithmetic() {
        int x = seed;
        for (int i = 0; i < 100000; i++) x = x * 31 + 7;
        return x;
    }

    private int staticCall() {
        int x = seed;
        for (int i = 0; i < 100000; i++) x = Benchmark.step(x);
        return x;
    }

    private int recursive() {
        int x = seed;
        return fib(19 + x);
    }

    private int arraySum() {
        int sum = 0;
        for (int n : numbers) sum += n;
        return sum;
    }

    private int arrayCopy() {
        for (int i = 0; i < numbers.length; i += 1024)
            System.arraycopy(numbers, i, copy, i, 1024);
        return copy[copy.length - 1];
    }

    private int sort() {
        int[] sorted = unsorted.clone();
        Arrays.sort(sorted);
        return Arrays.hashCode(sorted);
    }

    private int allocate() {
        int x = seed;
        int sum = 0;
        for (int i = 0; i < boxes.length; i++) boxes[i] = new Benchmark.Box(x + i);
        for (Benchmark.Box box : boxes) sum += box.value;
        return sum;
    }

    private int listGet() {
        int sum = 0;
        for (int i = 0; i < list.size(); i++) sum += list.get(i).value;
        return sum;
    }

    private int cachedHash() {
        int sum = 0;
        for (String key : keys) sum += key.hashCode();
        return sum;
    }

    private int mapGet() {
        int sum = 0;
        for (String key : keys) sum += map.get(key).intValue();
        return sum;
    }

    private int mapPut() {
        HashMap<String, Integer> fresh = new HashMap<String, Integer>(8192);
        for (int i = 0; i < keys.length; i++) {
            if (fresh.put(keys[i], values[i]) != null) throw new AssertionError(i);
        }
        inserted = fresh;
        return fresh.size();
    }

    private int buildString() {
        StringBuilder text = new StringBuilder();
        for (int i = 0; i < 500; i++) text.append("id=").append(i).append(',');
        return text.toString().hashCode();
    }

    // 每项任务独立编译。分派只在一整批操作开始时执行一次。
    private int run(int test) {
        switch (test) {
            case 0: return arithmetic();
            case 1: return staticCall();
            case 2: return recursive();
            case 3: return arraySum();
            case 4: return arrayCopy();
            case 5: return sort();
            case 6: return allocate();
            case 7: return listGet();
            case 8: return cachedHash();
            case 9: return mapGet();
            case 10: return mapPut();
            case 11: return buildString();
            default: throw new AssertionError(test);
        }
    }

    private void measure(int test, String name, int warmupMs, int sampleMs) {
        int expected = run(test);
        for (int sample = -1; sample < 7; sample++) {
            long duration = (sample < 0 ? warmupMs : sampleMs) * 1000000L;
            int count = 0;
            long start = System.nanoTime();
            long elapsed;
            do {
                int result = run(test);
                if (result != expected) throw new AssertionError(name);
                sink = result;
                count++;
                elapsed = System.nanoTime() - start;
            } while (elapsed < duration);
            if (test == 4 && !Arrays.equals(numbers, copy)) throw new AssertionError(name);
            if (test == 10) {
                for (int i = 0; i < keys.length; i++)
                    if (inserted.get(keys[i]) != values[i]) throw new AssertionError(i);
            }
            if (sample >= 0)
                System.out.println("RESULT " + name + " " + sample + " " + elapsed + " " + count + " " + sink);
        }
    }

    public static void main(String[] args) {
        if (args.length == 0) {
            System.out.println("READY");
            return;
        }
        int warmupMs = Integer.parseInt(args[0]);
        int sampleMs = Integer.parseInt(args[1]);
        JikesBench bench = new JikesBench();
        String[] names = {"arithmetic", "static_call", "fib20", "array_sum", "arraycopy", "sort",
                          "objects", "list_get", "hash_cached", "hashmap_get", "hashmap_put", "string"};
        for (int i = 0; i < names.length; i++) bench.measure(i, names[i], warmupMs, sampleMs);
    }
}
