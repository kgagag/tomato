public class RecursionProbe {
    static int fib(int n) {
        return n < 2 ? n : fib(n - 1) + fib(n - 2);
    }

    // The first branch may stop before the second one needs the shared subproblem.
    static int stride(int n) {
        return n < 4 ? n + 3 : stride(n - 3) ^ (stride(n - 1) + n);
    }

    static long choose(int n, int k) {
        return k == 0 || k == n ? 1L : choose(n - 1, k - 1) + choose(n - 1, k);
    }

    // Equal depth alone is insufficient. Both calls have different second arguments.
    static int tree(int n, int x) {
        return n <= 0 ? x : tree(n - 1, x * 31 + 1) + tree(n - 1, x * 31 + 2);
    }

    // The wide argument precedes the depth test and the last arguments spill to the stack.
    static long rotate(long a, int n, long b, long c, long d, long e) {
        if (n <= 0) return a;
        return rotate(b, n - 1, c, d, e, a + e);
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

    static class Node {
        final int value;
        Node left, right;
        Node(int n) { value = n; }
        int total() {
            return value + (left == null ? 0 : left.total()) + (right == null ? 0 : right.total());
        }
    }

    static class Special extends Node {
        static int visits;
        Special() { super(7); }
        int total() { visits++; return 100; }
    }

    static int walk(Node n) {
        return n == null ? 0 : n.value + walk(n.left) + walk(n.right);
    }

    static Node find(Node n, int value) {
        return n == null || n.value == value ? n : find(n.left, value);
    }

    static int required(Node n, int depth) {
        return depth == 0 ? n.value : required(n.left, depth - 1);
    }

    static void objects() {
        Node root = new Node(1);
        Node tail = root;
        for (int i = 2; i <= 12; i++) {
            tail.right = new Node(-i);
            tail = tail.left = new Node(i);
        }
        for (int i = 0; i < 100; i++) {
            if (walk(root) != 1 || root.total() != 1 || find(root, 12) != tail
                    || find(root, 99) != null || required(root, 11) != 12) throw new AssertionError();
        }
        System.gc();
        tail.left = new Special();
        if (root.total() != 101 || Special.visits != 1 || walk(root) != 8) throw new AssertionError();
        try {
            required(root, 13);
            throw new AssertionError();
        } catch (NullPointerException expected) {
            System.out.println("object recursion passed");
        }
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
        System.out.println(stride(5));
        System.out.println(stride(17));
        System.out.println(choose(16, 8));
        System.out.println(tree(8, Integer.MAX_VALUE));
        System.out.println(rotate(1L << 42, 18, 2, 3, 4, 5));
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

        objects();
        // Exceed the call budget and the native depth limit separately.
        System.out.println(fib(27));
        // The pure fib calls now share subproblems. This tree has distinct inputs.
        System.out.println(tree(17, 1));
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
