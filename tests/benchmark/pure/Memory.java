final class Memory extends Input {
    private static final class Row {
        int x, y, z;
        Row child;
        Row(int v, Row link) {
            x = v;
            y = v ^ 123;
            z = v >>> 7;
            child = link;
        }
    }

    private interface Op { int apply(int x); }
    private static class Add implements Op {
        int bias;
        Add(int n) { bias = n; }
        public int apply(int x) { return x * 3 + bias; }
    }
    private static final class Sub implements Op {
        int bias;
        Sub(int n) { bias = n; }
        public int apply(int x) { return x * 3 - bias; }
    }

    private final int[] buffer = new int[4096];
    private final int[][] grid = new int[64][64];
    private final Row[] rows = new Row[2048];
    private final Add add;
    private final Op single;
    private final Op[] options;
    private final int bias;
    private Row head;

    Memory(int seed) {
        super(seed);
        for (int i = 0; i < data.length; i++) grid[i / 64][i % 64] = data[i];
        for (int i = 0; i < rows.length; i++) {
            head = new Row(data[i], head);
            rows[i] = head;
        }
        bias = data[1];
        add = new Add(bias);
        single = add;
        options = new Op[] {add, new Sub(bias)};
    }

    int sequential() {
        for (int i = 0; i < data.length; i++) buffer[i] = data[i] + i;
        return digest(buffer);
    }

    int randomAccess() {
        int sum = 0;
        for (int i = 0; i < data.length; i++) sum += data[data[i] & 4095];
        return sum;
    }

    int twoDimensional() {
        int sum = 0;
        for (int i = 0; i < grid.length; i++) {
            int[] row = grid[i];
            for (int j = 0; j < row.length; j++) sum += row[j];
        }
        return sum;
    }

    int copy() {
        for (int i = 0; i < data.length; i++) buffer[i] = data[i];
        return digest(buffer);
    }

    int fields() {
        int sum = 0;
        for (int i = 0; i < rows.length; i++) {
            Row r = rows[i];
            sum += r.x + r.y + r.z;
        }
        return sum;
    }

    int writeFields() {
        for (int i = 0; i < rows.length; i++) {
            Row r = rows[i];
            int n = data[i + 1];
            r.x = n;
            r.y = n ^ 123;
            r.z = n >>> 7;
        }
        return fields();
    }

    int chain() {
        int sum = 0;
        for (Row r = head; r != null; r = r.child) sum += r.x;
        return sum;
    }

    int nestedObject() {
        int sum = 0;
        for (int i = 2; i < rows.length; i++) sum += rows[i].child.child.z;
        return sum;
    }

    private static int apply(int x, int delta) { return x * 3 + delta; }

    int staticCall() {
        int sum = 0;
        for (int i = 0; i < data.length; i++) sum += apply(data[i], bias);
        return sum;
    }

    int virtualCall() {
        int sum = 0;
        for (int i = 0; i < data.length; i++) sum += add.apply(data[i]);
        return sum;
    }

    int interfaceCall() {
        int sum = 0;
        for (int i = 0; i < data.length; i++) sum += single.apply(data[i]);
        return sum;
    }

    int polymorphic() {
        int sum = 0;
        for (int i = 0; i < data.length; i++) sum += options[data[i] & 1].apply(data[i]);
        return sum;
    }
}
