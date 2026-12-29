// Construct a fresh fixture for each case, outside the timed loop.
class Input {
    private int state;
    final int[] data = new int[4096];

    Input(int seed) {
        state = seed;
        for (int i = 0; i < data.length; i++) data[i] = next();
    }

    final int next() {
        int x = state;
        x ^= x << 13;
        x ^= x >>> 17;
        x ^= x << 5;
        state = x;
        return x;
    }

    static int digest(int[] a) {
        int h = 1;
        for (int i = 0; i < a.length; i++) h = 31 * h + a[i];
        return h;
    }
}
