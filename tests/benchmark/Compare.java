import java.util.Arrays;
import java.util.HashMap;
import java.util.Random;
import java.util.function.IntSupplier;

public class Compare {
    private static volatile int seed = 1;
    private static volatile int sink;
    private static Benchmark.Box[] boxes;
    private static int[] copied;

    // 按时间采样，让很快的 JVM 也能跑足够多次。每次执行完整任务，返回值参与校验。
    static void measure(String name, IntSupplier task) {
        int expected = task.getAsInt();
        for (int sample = -1; sample < 7; sample++) {
            long duration = sample < 0 ? 350_000_000L : 20_000_000L;
            long start = System.nanoTime();
            long elapsed;
            int count = 0;
            do {
                int value = task.getAsInt();
                if (value != expected) throw new AssertionError(name);
                sink = value;
                count++;
                elapsed = System.nanoTime() - start;
            } while (elapsed < duration);
            if (sample >= 0) System.out.println(name + " " + elapsed + " " + count + " " + sink);
        }
    }

    static int fib(int n) {
        return n < 2 ? n : fib(n - 1) + fib(n - 2);
    }

    public static void main(String[] args) {
        if (args.length == 0) return;
        measure("arithmetic", () -> {
            int x = seed;
            for (int i = 0; i < 100000; i++) x = x * 31 + 7;
            return x;
        });
        measure("static_call", () -> {
            int x = seed;
            for (int i = 0; i < 100000; i++) x = Benchmark.step(x);
            return x;
        });
        measure("fib20", () -> fib(19 + seed));

        Random random = new Random(42);
        int[] numbers = new int[65536];
        for (int i = 0; i < numbers.length; i++) numbers[i] = random.nextInt();
        measure("array_sum", () -> {
            int sum = 0;
            for (int n : numbers) sum += n;
            return sum;
        });
        copied = new int[numbers.length];
        measure("arraycopy", () -> {
            for (int i = 0; i < numbers.length; i += 1024)
                System.arraycopy(numbers, i, copied, i, 1024);
            return copied[copied.length - 1];
        });
        if (!Arrays.equals(numbers, copied)) throw new AssertionError("arraycopy");
        int[] unsorted = Arrays.copyOf(numbers, 2048);
        measure("sort", () -> {
            int[] values = unsorted.clone();
            Arrays.sort(values);
            return Arrays.hashCode(values);
        });

        // 对象存进静态数组，避免 HotSpot 把 new Box(x).value 直接化简成 x。
        boxes = new Benchmark.Box[10000];
        measure("objects", () -> {
            int x = seed;
            for (int i = 0; i < boxes.length; i++) boxes[i] = new Benchmark.Box(x + i);
            int sum = 0;
            for (Benchmark.Box box : boxes) sum += box.value;
            return sum;
        });
        HashMap<String, Integer> map = new HashMap<>();
        String[] keys = new String[1024];
        for (int i = 0; i < keys.length; i++) {
            keys[i] = "user-" + i;
            map.put(keys[i], i);
        }
        measure("hashmap", () -> {
            int sum = 0;
            for (int i = 0; i < 4096; i++) sum += map.get(keys[i & 1023]);
            return sum;
        });
        measure("string", () -> {
            StringBuilder text = new StringBuilder();
            for (int i = 0; i < 500; i++) text.append("id=").append(i).append(',');
            return text.toString().hashCode();
        });
    }
}
