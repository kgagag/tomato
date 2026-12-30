import java.util.HashMap;

public class BranchProbe {
    static class Cell {
        int value = 41;
    }

    static class List extends java.util.ArrayList<Integer> {
        int bump() { return ++modCount; }
    }

    static class Child extends BranchProbe {
        int adjust(int x) { return x - 10; }
    }

    int adjust(int x) { return x + 10; }

    int call(boolean take, int x) {
        return take ? adjust(x) : x;
    }

    static int read(boolean take, Cell cell) {
        return take ? cell.value : 1;
    }

    // javac reuses a local slot for a reference, a long and an int.
    static int merge(int choice, Cell cell) {
        int result;
        switch (choice) {
            case 0: {
                Object tmp = cell;
                result = tmp == null ? 0 : 7;
                break;
            }
            case 1: {
                long tmp = choice + 9L;
                result = (int) tmp;
                break;
            }
            default: {
                int tmp = choice * 2;
                result = tmp + 3;
            }
        }
        return result + choice;
    }

    static int arrayLength(Object value) {
        return value instanceof Cell[] ? ((Cell[]) value).length : -1;
    }

    static long loop(int n, long preserved) {
        int sum = 0;
        for (int i = 0; i < n; i++) {
            if ((i & 1) == 0) {
                long tmp = i + 10L;
                sum += (int) tmp;
            } else {
                int tmp = i - 10;
                sum += tmp;
            }
        }
        return preserved + sum;
    }

    // A break jumps past the first backedge. The destination reads both live locals.
    static long earlyExit(int n, int stop) {
        long sum = 0;
        int i = 0;
        while (i < n) {
            sum += i++;
            if (i == stop) break;
            if ((i & 1) != 0) continue;
            sum += 3;
        }
        return sum * 7 + i;
    }

    static int replace(HashMap<String, Integer> map, String[] keys, Integer value) {
        int count = 0;
        for (int i = 0; i < keys.length; i++) {
            if (map.put(keys[i], value) != null) count++;
        }
        return count;
    }

    // Keep the driver interpreted so the tested methods get their own JIT entries.
    public static synchronized void main(String[] args) {
        List list = new List();
        java.util.concurrent.atomic.AtomicInteger a = new java.util.concurrent.atomic.AtomicInteger(-1);
        java.util.concurrent.atomic.AtomicLong b = new java.util.concurrent.atomic.AtomicLong(1L << 40);
        long total = 0;
        for (int i = 0; i < 5000; i++) {
            total += list.bump() + a.getAndIncrement() + b.getAndAdd(-5L);
        }
        System.out.println(total);
        Cell cell = new Cell();
        BranchProbe base = new BranchProbe();
        Cell[] cells = {cell};
        int sum = 0;
        for (int i = 0; i < 1500; i++) {
            sum += merge(i % 3, cell) + read(false, cell) + base.call(false, i);
            sum += arrayLength(cells);
        }
        System.out.println(sum);
        System.out.println(arrayLength(cell));
        System.out.println(loop(20000, 1L << 40));
        System.out.println(earlyExit(80001, 66001));
        System.out.println(earlyExit(80001, -1));
        System.out.println(read(true, cell));
        System.out.println(base.call(true, 8));
        System.out.println(new Child().call(true, 8));

        String[] keys = new String[4096];
        HashMap<String, Integer> map = new HashMap<>();
        for (int i = 0; i < keys.length; i++) {
            keys[i] = "key-" + i;
            map.put(keys[i], i);
            if (i == 0 && args.length > 0) map.put(keys[i], -1);
        }
        for (int i = 0; i < 3; i++) System.out.println(replace(map, keys, i));
        System.out.println(map.get(keys[0]));
    }
}
