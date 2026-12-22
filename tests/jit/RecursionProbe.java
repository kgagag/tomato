public class RecursionProbe {
    static int fib(int n) {
        return n < 2 ? n : fib(n - 1) + fib(n - 2);
    }

    static long product(int n, long acc) {
        return n <= 1 ? acc : product(n - 1, acc * n);
    }

    static double sum(long n, double acc, float step) {
        return n == 0 ? acc : sum(n - 1, acc + step, step);
    }

    static float halve(float x, int n) {
        return n == 0 ? x : halve(x / 2, n - 1);
    }

    static boolean even(int n) {
        return n < 2 ? n == 0 : even(n - 2);
    }

    static int depth(int n) {
        return n == 0 ? 1 : 1 + depth(n - 1);
    }

    static int divide(int n, int x) {
        if (n == 0) return 100 / x;
        return n + divide(n - 1, x - 1);
    }

    static int writes;
    static int update(int n) {
        if (n == 0) return 1;
        writes++;
        return update(n - 1) + n;
    }

    public static void main(String[] args) {
        System.out.println(fib(20));
        System.out.println(fib(20));
        System.out.println(product(18, 1L));
        System.out.println(sum(17L, 1.25, 0.5f));
        System.out.println(halve(128, 6));
        System.out.println(even(24));
        System.out.println(even(25));
        if (args.length == 0) return;

        if (args.length == 2) {
            // Tomato has its own fixed Java frame limit. Compare both execution modes.
            for (int n = 1020; n <= 1025; n++) {
                try {
                    System.out.println(depth(n));
                } catch (StackOverflowError e) {
                    System.out.println("overflow at " + n);
                }
            }
            return;
        }

        // Exceed the call budget and the native depth limit separately.
        System.out.println(fib(27));
        System.out.println(depth(220));
        try {
            System.out.println(divide(9, 9));
        } catch (ArithmeticException e) {
            System.out.println("division by zero");
        }
        System.out.println(divide(9, 11));
        System.out.println(update(100));
        System.out.println(writes);
        try {
            System.out.println(depth(1000000));
        } catch (StackOverflowError e) {
            System.out.println("stack overflow");
        }
        System.out.println(fib(12));
    }
}
