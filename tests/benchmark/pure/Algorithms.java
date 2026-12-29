final class Algorithms extends Input {
    private final int[] work = new int[1024], scratch = new int[1024];
    private final int[] ordered = new int[4096];
    private final Node tree;

    static final class Node {
        int key;
        Node left, right;
        Node(int value) { key = value; }
    }

    Algorithms(int seed) {
        super(seed);
        for (int i = 0; i < ordered.length; i++) ordered[i] = data[i];
        quick(ordered, 0, ordered.length - 1);
        tree = balanced(0, ordered.length);
    }

    private Node balanced(int lo, int hi) {
        if (lo == hi) return null;
        int mid = (lo + hi) >>> 1;
        Node n = new Node(ordered[mid]);
        n.left = balanced(lo, mid);
        n.right = balanced(mid + 1, hi);
        return n;
    }

    private static int fib(int n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
    int fibonacci() { return fib(18 + (data[0] & 1)); }

    // The checksum depends on the order of the moves.
    private static int move(int n, int from, int to, int h) {
        if (n == 0) return h;
        int via = 3 - from - to;
        h = move(n - 1, from, via, h);
        return move(n - 1, via, to, h * 31 + from * 3 + to);
    }

    int hanoi() { return move(11, 0, 2, data[0]); }

    private int find(int x, int lo, int hi) {
        if (lo >= hi) return -1;
        int mid = (lo + hi) >>> 1;
        int item = ordered[mid];
        if (item == x) return mid;
        if (x < item) return find(x, lo, mid);
        return find(x, mid + 1, hi);
    }

    int binarySearch() {
        int sum = 0;
        for (int i = 0; i < 512; i++) sum += find(data[i], 0, ordered.length);
        return sum;
    }

    private static int visit(Node n) {
        if (n == null) return 0;
        return visit(n.left) + n.key + visit(n.right);
    }
    int traversal() { return visit(tree); }

    private void reset() {
        for (int i = 0; i < work.length; i++) work[i] = data[i];
    }

    static void quick(int[] array, int lo, int hi) {
        int i = lo, j = hi, pivot = array[(lo + hi) >>> 1];
        while (i <= j) {
            while (array[i] < pivot) i++;
            while (array[j] > pivot) j--;
            if (i <= j) {
                int t = array[i];
                array[i++] = array[j];
                array[j--] = t;
            }
        }
        if (lo < j) quick(array, lo, j);
        if (i < hi) quick(array, i, hi);
    }

    int quickSort() {
        reset();
        quick(work, 0, work.length - 1);
        return digest(work);
    }

    private void merge(int lo, int hi) {
        if (hi - lo < 2) return;
        int mid = (lo + hi) >>> 1;
        merge(lo, mid);
        merge(mid, hi);
        int left = lo, right = mid;
        for (int i = lo; i < hi; i++) {
            if (right == hi || (left < mid && work[left] <= work[right])) scratch[i] = work[left++];
            else scratch[i] = work[right++];
        }
        for (int i = lo; i < hi; i++) work[i] = scratch[i];
    }

    int mergeSort() {
        reset();
        merge(0, work.length);
        return digest(work);
    }

    private void sift(int root, int end) {
        int v = work[root];
        int child = root * 2 + 1;
        while (child < end) {
            if (child + 1 < end && work[child] < work[child + 1]) child++;
            if (v >= work[child]) break;
            work[root] = work[child];
            root = child;
            child = root * 2 + 1;
        }
        work[root] = v;
    }

    int heapSort() {
        reset();
        for (int i = work.length / 2 - 1; i >= 0; i--) sift(i, work.length);
        for (int end = work.length - 1; end > 0; end--) {
            int top = work[0];
            work[0] = work[end];
            work[end] = top;
            sift(0, end);
        }
        return digest(work);
    }

    int insertionSort() {
        reset();
        for (int i = 1; i < work.length; i++) {
            int v = work[i], j = i;
            while (j > 0 && work[j - 1] > v) {
                work[j] = work[j - 1];
                j--;
            }
            work[j] = v;
        }
        return digest(work);
    }
}
