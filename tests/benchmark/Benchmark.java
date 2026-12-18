// Measure only the Java loops. Print the result so the runner can check each sample.
public class Benchmark {
    static final class Box {
        final int value;
        Box(int value) { this.value = value; }
    }

    static int step(int x) { return x * 31 + 7; }

    static void sample(int rounds) {
        int x = 1;
        long start = System.nanoTime();
        for (int i = 0; i < rounds; i++) x = x * 31 + 7;
        report("arithmetic", start, x);

        x = 1;
        start = System.nanoTime();
        for (int i = 0; i < rounds; i++) x = step(x);
        report("call", start, x);

        x = 1;
        start = System.nanoTime();
        for (int i = 0; i < rounds; i++) x = new Box(x * 31 + 7).value;
        report("allocation", start, x);
    }

    static void report(String name, long start, int result) {
        long elapsed = System.nanoTime() - start;
        System.out.println(name + " " + elapsed + " " + result);
    }

    public static void main(String[] args) {
        int rounds = Integer.parseInt(args[0]);
        int samples = Integer.parseInt(args[1]);
        sample(rounds);
        for (int i = 0; i < samples; i++) sample(rounds);
    }
}
