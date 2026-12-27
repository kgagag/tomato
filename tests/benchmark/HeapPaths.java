// Arrays escape the timed calls. Each task processes N elements or allocations.
public final class HeapPaths {
    static final int N = 1024;
    final int[] ids = new int[N];
    final byte[] bytes = new byte[N];
    final char[] chars = new char[N];
    final long[] totals = new long[N];
    final int[][] rows = new int[N][];
    final Object[][] refs = new Object[N][];
    final byte[] copied = new byte[N * 65];

    HeapPaths() {
        for (int i = 0; i < N; i++) {
            ids[i] = i * 31;
            bytes[i] = (byte)(i + 13);
        }
    }

    int fields() {
        int sum = 0;
        for (int i = 0; i < ids.length; i++) {
            chars[i] = (char)(ids[i] + bytes[i]);
            totals[i] = (long)chars[i] * i;
            sum += (int)totals[i];
        }
        return sum;
    }

    int primitive() {
        for (int i = 0; i < N; i++) rows[i] = new int[4 + (i & 7)];
        return rows[N - 1].length;
    }

    int references() {
        for (int i = 0; i < N; i++) refs[i] = new Object[4 + (i & 7)];
        return refs[N - 1].length;
    }

    int oddCopy() {
        for (int i = 0; i < N; i++)
            System.arraycopy(bytes, i & 511, copied, i * 65, 65);
        return copied[copied.length - 1];
    }

    public static void main(String[] args) {
        if (args.length == 0) return;
        HeapPaths p = new HeapPaths();
        Compare.measure("array_fields", p::fields);
        Compare.measure("new_ints", p::primitive);
        Compare.measure("new_refs", p::references);
        Compare.measure("odd_copy", p::oddCopy);
        for (int i = 0; i < N; i++) {
            int len = 4 + (i & 7);
            if (p.rows[i].length != len || p.refs[i].length != len
                    || p.rows[i][len - 1] != 0 || p.refs[i][len - 1] != null
                    || p.totals[i] != (long)(char)(p.ids[i] + p.bytes[i]) * i)
                throw new AssertionError(i);
            for (int j = 0; j < 65; j++)
                if (p.copied[i * 65 + j] != p.bytes[(i & 511) + j]) throw new AssertionError(i);
        }
    }
}
