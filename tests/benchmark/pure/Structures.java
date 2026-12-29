final class Structures extends Input {
    static final class Entry {
        final int key;
        int value;
        Entry next;
        Entry(int k, int v, Entry n) { key = k; value = v; next = n; }
    }

    static final class Table {
        Entry[] buckets;
        int size;
        Table(int capacity) { buckets = new Entry[capacity]; }

        private int slot(int key) {
            return (key ^ (key >>> 16)) & (buckets.length - 1);
        }

        int get(int key) {
            for (Entry n = buckets[slot(key)]; n != null; n = n.next)
                if (n.key == key) return n.value;
            return 0;
        }

        void put(int key, int value) {
            int i = slot(key);
            for (Entry n = buckets[i]; n != null; n = n.next) {
                if (n.key == key) {
                    n.value = value;
                    return;
                }
            }
            buckets[i] = new Entry(key, value, buckets[i]);
            if (++size * 4 > buckets.length * 3) grow();
        }

        void remove(int key) {
            int i = slot(key);
            Entry prev = null;
            for (Entry n = buckets[i]; n != null; n = n.next) {
                if (n.key == key) {
                    if (prev == null) buckets[i] = n.next;
                    else prev.next = n.next;
                    size--;
                    return;
                }
                prev = n;
            }
        }

        private void grow() {
            Entry[] old = buckets;
            buckets = new Entry[old.length * 2];
            for (int i = 0; i < old.length; i++) {
                Entry n = old[i];
                while (n != null) {
                    Entry next = n.next;
                    int target = slot(n.key);
                    n.next = buckets[target];
                    buckets[target] = n;
                    n = next;
                }
            }
        }

        int checksum() {
            int sum = size;
            for (int i = 0; i < buckets.length; i++)
                for (Entry n = buckets[i]; n != null; n = n.next) sum += n.key ^ n.value;
            return sum;
        }
    }

    private final Table normal = new Table(2048), crowded = new Table(2048);
    private final int[] collisionKeys = new int[1024];

    Structures(int seed) {
        super(seed);
        for (int i = 0; i < 1024; i++) {
            normal.put(data[i], data[i + 1024]);
            // Invert the spread function to distribute 1024 keys over just 32 buckets.
            int h = (i << 11) | (data[i] & 31);
            collisionKeys[i] = h ^ (h >>> 16);
            crowded.put(collisionKeys[i], data[i + 1024]);
        }
    }

    int lookup() {
        int h = 1;
        for (int i = 0; i < 1024; i++) h = h * 31 + normal.get(data[i]);
        return h;
    }

    int collisions() {
        int h = 1;
        for (int i = 0; i < 1024; i++) h = h * 31 + crowded.get(collisionKeys[i]);
        return h;
    }

    private int build(int capacity) {
        Table t = new Table(capacity);
        for (int i = 0; i < 1024; i++) t.put(data[i], data[i + 1024]);
        return t.checksum();
    }

    int insert() { return build(2048); }
    int resize() { return build(8); }

    private static final class Vector {
        int[] values = new int[8];
        int size;
        void add(int v) {
            if (size == values.length) {
                int[] next = new int[size * 2];
                for (int i = 0; i < size; i++) next[i] = values[i];
                values = next;
            }
            values[size++] = v;
        }
    }

    int vector() {
        Vector v = new Vector();
        for (int i = 0; i < data.length; i++) v.add(data[i]);
        return digest(v.values);
    }

    int linkedList() {
        Entry head = null;
        for (int i = data.length - 1; i >= 0; i--) head = new Entry(i, data[i], head);
        int h = 1;
        for (Entry n = head; n != null; n = n.next) h = h * 31 + n.value;
        return h;
    }

    int searchTree() {
        Algorithms.Node root = new Algorithms.Node(data[0]);
        for (int i = 1; i < 1024; i++) {
            int x = data[i];
            Algorithms.Node n = root;
            while (true) {
                if (x < n.key) {
                    if (n.left == null) { n.left = new Algorithms.Node(x); break; }
                    n = n.left;
                } else {
                    if (n.right == null) { n.right = new Algorithms.Node(x); break; }
                    n = n.right;
                }
            }
        }
        return ordered(root, 1);
    }

    private static int ordered(Algorithms.Node n, int h) {
        if (n == null) return h;
        return ordered(n.right, ordered(n.left, h) * 31 + n.key);
    }

    private static final class MinHeap {
        int[] values = new int[1024];
        int size;
        void offer(int x) {
            int i = size++;
            while (i > 0) {
                int parent = (i - 1) >>> 1;
                if (values[parent] <= x) break;
                values[i] = values[parent];
                i = parent;
            }
            values[i] = x;
        }
        int poll() {
            int result = values[0], last = values[--size], i = 0;
            while (i * 2 + 1 < size) {
                int child = i * 2 + 1;
                if (child + 1 < size && values[child + 1] < values[child]) child++;
                if (last <= values[child]) break;
                values[i] = values[child];
                i = child;
            }
            values[i] = last;
            return result;
        }
    }

    int priorityQueue() {
        MinHeap heap = new MinHeap();
        for (int i = 0; i < 1024; i++) heap.offer(data[i]);
        int h = 1;
        while (heap.size > 0) h = h * 31 + heap.poll();
        return h;
    }
}
