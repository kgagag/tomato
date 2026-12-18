package tomato.test;

public class FullGcTest {
    private static class Base {
        Object link;
    }

    private static class Node extends Base {
        Node link;
        int[][] data;
    }

    private static Node root;

    private static void makeCycle() {
        root = new Node();
        root.link = new Node();
        root.link.link = root;
        root.link.data = new int[3][7];
        root.link.data[2][4] = 123;
        ((Base) root).link = new Object[]{new byte[]{42}, root};
    }

    // Each pass allocates more than the default 4 MiB heap.
    static void churn() {
        for (int i = 0; i < 640; i++) {
            byte[] bytes = new byte[8192];
            if (bytes[0] != 0 || bytes[8191] != 0) throw new AssertionError();
            bytes[0] = 1;
            bytes[8191] = 2;
        }
    }

    public static int test() {
        makeCycle();
        int hash = System.identityHashCode(root.link);
        churn();
        Object[] values = (Object[]) ((Base) root).link;
        boolean ok = root.link.link == root && values[1] == root
                && ((byte[]) values[0])[0] == 42 && root.link.data[2][4] == 123
                && hash == System.identityHashCode(root.link);
        root = null;
        return ok ? Result.SUCCESS : Result.FAILED;
    }

    public static int testExplicit() {
        Object live = new Object();
        Object[] array = { live };
        System.gc();
        return array[0] == live ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (Result.report("FullGcTest", test()) != Result.SUCCESS) throw new AssertionError();
        Result.check("FullGcTest", testExplicit(), "testExplicit");
    }
}
