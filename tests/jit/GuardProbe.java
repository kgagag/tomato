import java.util.ArrayList;
import java.util.ConcurrentModificationException;

// A loop may reuse the object's identity, but its fields and array elements can still change.
public final class GuardProbe {
    interface Step { int next(); }

    static class Counter implements Step {
        int value;
        public int next() { return ++value; }
    }

    static final class DoubleStep extends Counter {
        public int next() { return value += 2; }
    }

    static int call(Step step) { return step.next(); }

    static int repeat(Counter c, int n) {
        int sum = 0;
        for (int i = 0; i < n; i++) sum += call(c) + c.value;
        return sum;
    }

    // The caller has no loop of its own. The loop in repeat still sees both receiver types.
    static int wrapped(Counter c) {
        return repeat(c, 16) + c.value;
    }

    // Inlining repeat here changes its receiver within one compiled invocation.
    static int nested(Counter[] counters) {
        int sum = 0;
        for (int i = 0; i < counters.length; i++) sum += repeat(counters[i], 8);
        return sum;
    }

    static byte[] pressure;
    static synchronized void pause() { pressure = new byte[32768]; }

    static int resume(Counter c) {
        int sum = 0;
        for (int i = 0; i < 32; i++) {
            sum += call(c);
            if ((i & 7) == 7) pause();
            sum += c.value;
        }
        return sum;
    }

    static int indexed(int[] a, int n, int index) {
        int sum = 0;
        for (int i = 0; i < n; i++) {
            a[0] = a[0] + 1;
            sum += a[7] + a[i == 3 ? index : 0];
        }
        return sum;
    }

    static void bounds(int[] a, int index, int writes) {
        try {
            indexed(a, 8, index);
            throw new AssertionError("missing bounds check");
        } catch (ArrayIndexOutOfBoundsException expected) {
            if (a[0] != writes) throw new AssertionError("wrong number of writes");
        }
    }

    static final class Cursor {
        final Counter owner;
        int index;
        Cursor(Counter owner) { this.owner = owner; }
    }

    static synchronized void advance(Cursor c) {
        c.index += 10;
        System.gc();
    }

    // A second instance shares the same field offsets. A call can change the first one.
    static int walk(Counter owner, Cursor other, Cursor[] saved, int change) {
        Cursor local = new Cursor(owner);
        int sum = 0;
        for (int i = 0; i < 32; i++) {
            other.index += 2;
            local.index++;
            if (i == change) {
                saved[0] = local;
                advance(saved[0]);
            }
            sum += local.index + local.owner.next() + other.index;
        }
        if (local.index != (change < 0 ? 32 : 42)) throw new AssertionError("stale cursor");
        return sum;
    }

    static int traverse(ArrayList<Object> list, int change) {
        int sum = 0, i = 0;
        for (Object item : list) {
            sum += ((Counter) item).next();
            if (i++ == change) list.add(item);
        }
        return sum;
    }

    // The increment happens before the load. A failed guard must neither skip nor repeat it.
    static int scan(Object[] items, int start, int end, int stop) {
        Cursor local = new Cursor(null);
        local.index = start;
        int sum = 0;
        try {
            while (local.index < end) {
                if (local.index == stop) break;
                sum = sum * 31 + (Integer) items[local.index++];
            }
        } catch (ClassCastException e) {
            return 100000 + local.index;
        } catch (NullPointerException e) {
            return 200000 + local.index;
        } catch (ArrayIndexOutOfBoundsException e) {
            return 300000 + local.index;
        }
        return sum + local.index;
    }

    static int readList(ArrayList<Object> items, int change) {
        int sum = 0;
        for (Object item : items) {
            sum += (Integer) item;
            if (sum == change) items.add(item);
        }
        return sum;
    }

    // A separate caller reads the heap field after the cursor escapes.
    static Cursor locate(int[] items, int limit) {
        Cursor cursor = new Cursor(null);
        while (cursor.index < limit) {
            if (items[cursor.index] < 0) break;
            cursor.index++;
        }
        return cursor;
    }

    static int fastLoops() {
        int[] numbers = new int[8201];
        Object[] items = new Object[65];
        ArrayList<Object> list = new ArrayList<>();
        for (int i = 0; i < items.length; i++) {
            items[i] = i + 1;
            list.add(items[i]);
        }
        int sum = 0;
        for (int i = 0; i < 1800; i++) {
            sum += scan(items, 0, items.length, -1);
            sum += readList(list, -1);
            sum += locate(numbers, 65).index;
        }
        // Stop on either side of the compiled loop budget and after a second re-entry.
        for (int i : new int[]{0, 1, 2, 31, 4094, 4095, 4096, 8200}) {
            numbers[i] = -1;
            Cursor result = locate(numbers, numbers.length);
            if (result.index != i) throw new AssertionError("cursor writeback");
            numbers[i] = 0;
        }
        if (scan(null, 0, 0, -1) != 0 || scan(items, -1, 20, -2) != 300000
                || scan(items, 0, 67, -1) != 300066) throw new AssertionError("range exit");
        for (int i : new int[]{0, 1, 2, 15, 32, 63, 64}) {
            sum += scan(items, 0, items.length, i);
            items[i] = "wrong";
            if (scan(items, 0, items.length, -1) != 100001 + i) throw new AssertionError("cast exit");
            items[i] = null;
            if (scan(items, 0, items.length, -1) != 200001 + i) throw new AssertionError("null exit");
            items[i] = i + 1;
        }
        try {
            readList(list, 120);
            throw new AssertionError("iterator failed to see modification");
        } catch (ConcurrentModificationException expected) {}
        return sum + list.size();
    }

    static long iterators() {
        ArrayList<Object> list = new ArrayList<>();
        if (traverse(list, -1) != 0) throw new AssertionError("empty list");
        Counter one = new Counter(), two = new DoubleStep();
        Cursor other = new Cursor(two);
        Cursor[] saved = new Cursor[1];
        for (int i = 0; i < 64; i++) list.add(one);
        long total = 0;
        for (int i = 0; i < 1800; i++) {
            total += walk((i & 1) == 0 ? one : two, other, saved, -1);
            total += traverse(list, -1);
        }
        total += walk(one, other, saved, 15);
        if (saved[0].index != 42 || saved[0].owner != one) throw new AssertionError("escaped cursor");
        list.set(30, two);
        int before = two.value;
        total += traverse(list, -1);
        if (two.value != before + 2) throw new AssertionError("subclass dispatch");
        list.set(30, null);
        try {
            traverse(list, -1);
            throw new AssertionError("missing null check");
        } catch (NullPointerException expected) {}
        list.set(30, "wrong type");
        try {
            traverse(list, -1);
            throw new AssertionError("missing cast check");
        } catch (ClassCastException expected) {}
        list.set(30, one);
        try {
            traverse(list, 12);
            throw new AssertionError("stale modCount");
        } catch (ConcurrentModificationException expected) {}
        return total + one.value + two.value;
    }

    static final class State {
        int current;
        void set(int x) { current = x; }
        int get() { return current; }
    }

    // The read is eligible for forwarding only when the actual field addresses match.
    static int transfer(State write, State read, int[] values, int limit) {
        int sum = 0;
        for (int i = 0; i < limit; i++) {
            write.set(values[i]);
            sum += read.get();
        }
        return sum;
    }

    // A failing bounds check after the store must see the latest value.
    static int afterWrite(State state, int[] values, int[] more) {
        int sum = 0;
        for (int i = 0; i < values.length; i++) {
            state.set(values[i]);
            sum += state.get() + more[i];
        }
        return sum;
    }

    static final int OFFSET = Integer.parseInt("11");
    interface Item { int get(); }
    static final class Positive implements Item { public int get() { return 3; } }
    static final class Negative implements Item { public int get() { return -5; } }

    static int itemSum(Object[] items) {
        int sum = 0;
        for (int i = 0; i < items.length; i++) sum += ((Item) items[i]).get() + OFFSET;
        return sum;
    }

    static long extremes(int i, int j, long a, long b) {
        return Math.max(i, j) * 17L + Math.min(i, j) + Math.max(a, b) * 13 + Math.min(a, b);
    }

    static synchronized long forwarding() {
        State a = new State(), b = new State();
        b.set(41);
        int[] values = new int[8201];
        for (int i = 0; i < values.length; i++) values[i] = i - 9;
        Object[] items = new Object[32];
        for (int i = 0; i < items.length; i++) items[i] = new Positive();
        long total = 0;
        int[] small = {1, 7, -3, 5, 8, 0, 42, 19};
        for (int i = 0; i < 1800; i++) {
            total += transfer(a, a, values, 32);
            total += afterWrite(a, small, small);
            total += itemSum(items);
            total += extremes(i, -i, -10000000000L + i, i);
        }
        total += extremes(Integer.MIN_VALUE, Integer.MAX_VALUE, Long.MAX_VALUE, Long.MIN_VALUE);
        total += extremes(Integer.MAX_VALUE, Integer.MIN_VALUE, Long.MIN_VALUE, Long.MAX_VALUE);
        if (transfer(a, b, values, 8201) != 41 * 8201 || a.get() != 8191)
            throw new AssertionError("same offset, different receivers");
        if (transfer(a, a, values, 8201) != (4100 - 9) * 8201 || a.get() != 8191)
            throw new AssertionError("poll or re-entry lost field write");
        if (transfer(null, null, null, 0) != 0) throw new AssertionError("zero-trip write");
        try {
            transfer(a, null, values, 2);
            throw new AssertionError("missing null read");
        } catch (NullPointerException expected) {
            if (a.get() != -9) throw new AssertionError("lost store before null");
        }
        for (int n : new int[]{1, 17, 4095, 4096, 8199}) {
            try {
                afterWrite(a, values, new int[n]);
                throw new AssertionError("missing bounds check");
            } catch (ArrayIndexOutOfBoundsException expected) {
                if (a.get() != n - 9) throw new AssertionError("lost store before bounds");
            }
        }
        items[20] = new Negative();
        if (itemSum(items) != 32 * 14 - 8) throw new AssertionError("interface dispatch");
        items[20] = "bad";
        try {
            itemSum(items);
            throw new AssertionError("missing interface cast");
        } catch (ClassCastException expected) {}
        items[20] = null;
        try {
            itemSum(items);
            throw new AssertionError("missing null check after cast");
        } catch (NullPointerException expected) {}
        return total;
    }

    // Both accumulators depend on the preceding iteration, including at a slow exit.
    static int fold(String[] words, int count) {
        int a = 3, b = 7;
        try {
            for (int i = 0; i < count; i++) {
                int next = a * 31 + words[i].hashCode();
                a = b;
                b = next;
            }
        } catch (NullPointerException expected) {
            return a - b;
        } catch (ArrayIndexOutOfBoundsException expected) {
            return b - a;
        }
        return a ^ b;
    }

    // Include the index in the checksum so a repeated or skipped element changes the result.
    static int rangeSum(Counter[] items, int start, int end) {
        int sum = 17;
        try {
            for (int i = start; i < end; i++) sum = 31 * sum + items[i].value + i;
        } catch (NullPointerException expected) {
            return ~sum;
        } catch (ArrayIndexOutOfBoundsException expected) {
            return sum ^ 0x40000000;
        }
        return sum;
    }

    static long wideSum(Counter[] items) {
        long sum = 1L << 40;
        for (Counter item : items) sum += item.value;
        return sum;
    }

    static synchronized long countedLoops() {
        Counter a = new Counter(), b = new Counter();
        a.value = 0x7fffffff;
        b.value = -13;
        Counter[] items = new Counter[8201];
        for (int i = 0; i < items.length; i++) items[i] = (i & 1) == 0 ? a : b;
        long total = 0;
        for (int i = 0; i < 200; i++) {
            total += rangeSum(items, 7, 128);
            total ^= wideSum(items);
        }
        System.gc();
        total += wideSum(items);
        total += rangeSum(null, 1, 0);
        total += rangeSum(items, -1, 3);
        total += rangeSum(items, 7, items.length + 1);
        // Stop before either half of a pair, on both sides of a poll, and at an odd tail.
        for (int n : new int[]{0, 1, 2, 3, 4, 5, 4094, 4095, 4096, 4097, 8192, 8193}) {
            int i = 7 + n;
            total += rangeSum(items, 7, i);
            Counter saved = items[i];
            items[i] = null;
            total += rangeSum(items, 7, items.length);
            items[i] = saved;
        }
        return total;
    }

    // The longer branch is hot at compile time. Later it disappears for part or all of a call.
    static int selected(int[] ids, int[] prices) {
        int sum = 0;
        for (int id : ids) {
            if (id > 0) sum += 3 * prices[id] + id;
        }
        return sum;
    }

    static int optional(int[] a, int[] b, boolean use) {
        int sum = 0;
        for (int i = 0; i < a.length; i++) {
            sum += a[i];
            if (use) sum += b[5] + a[5];
        }
        return sum;
    }

    // Different operations make a jump to the wrong compiled loop observable.
    static int independent(int[] a, int[] b) {
        int sum = 0;
        for (int i = 0; i < a.length; i++) sum += a[i];
        for (int i = 0; i < b.length; i++) sum -= b[i];
        return sum;
    }

    static synchronized long loopGuards() {
        int[] a = {1, 2, 3}, b = new int[8195];
        for (int i = 0; i < b.length; i++) b[i] = i + 1;
        long total = 0;
        for (int i = 0; i < 300; i++) {
            total += optional(a, null, false);
            total += optional(b, a, false);
            total += independent(a, b);
            total += 2L * independent(b, a);
        }
        System.gc();
        if (optional(new int[0], null, true) != 0) throw new AssertionError();
        try {
            optional(a, null, true);
            throw new AssertionError("expected first access to throw");
        } catch (NullPointerException expected) {}
        try {
            optional(b, a, true);
            throw new AssertionError("expected short array to throw");
        } catch (ArrayIndexOutOfBoundsException expected) {}
        return total + optional(b, b, true) + independent(b, a);
    }

    static synchronized long changingBranches() {
        int[] ids = new int[8195];
        int[] prices = {0, 11, 23};
        long total = 0;
        for (int i = 0; i < ids.length; i++) ids[i] = 1 + (i & 1);
        for (int i = 0; i < 500; i++) total += selected(ids, prices);
        total += selected(new int[ids.length], null);
        for (int i = 0; i < ids.length; i++) {
            if (i % 97 < 32) ids[i] = 0;
        }
        total += selected(ids, prices);
        ids[4096] = prices.length;
        try {
            selected(ids, prices);
            throw new AssertionError("missing bounds check after branch change");
        } catch (ArrayIndexOutOfBoundsException expected) {}
        ids[4096] = 2;
        return total + selected(ids, prices);
    }

    static synchronized long arrayLoops() {
        String[] words = new String[8195];
        for (int i = 0; i < words.length; i++) words[i] = (i & 1) == 0 ? "red" : "green";
        long total = fold(null, 0);
        for (int i = 0; i < 1000; i++) total += fold(words, 31);
        System.gc();
        for (int i : new int[]{0, 1, 2, 3, 4, 4094, 4095, 4096, 4097, 8193, 8194}) {
            String saved = words[i];
            total += fold(words, i);
            words[i] = "\0"; // non-empty string with a zero hash, forcing the character loop
            total += fold(words, i + 1);
            words[i] = null;
            total += fold(words, words.length);
            words[i] = saved;
        }
        return total + fold(words, words.length + 1);
    }

    public static synchronized void main(String[] args) {
        Counter one = new Counter(), two = new DoubleStep();
        Counter[] counters = {one, two, one, new Counter()};
        int[] a = new int[8];
        a[7] = 23;
        long total = 0;
        for (int i = 0; i < 1800; i++) {
            total += repeat(one, 32);
            total += indexed(a, 8, 7);
            total += nested(counters);
            total += wrapped(counters[i & 3]);
        }
        for (int i = 0; i < 120; i++) total += resume((i & 1) == 0 ? one : two);
        if (repeat(null, 0) != 0 || indexed(null, 0, 0) != 0 || indexed(new int[0], 0, 0) != 0)
            throw new AssertionError("zero-trip loop");
        try {
            repeat(null, 1);
            throw new AssertionError("missing null receiver check");
        } catch (NullPointerException expected) {}
        try {
            indexed(null, 1, 0);
            throw new AssertionError("missing null array check");
        } catch (NullPointerException expected) {}
        bounds(new int[7], 0, 1);
        bounds(new int[8], -1, 4);
        bounds(new int[8], 8, 4);
        System.out.println(total);
        System.out.println(one.value);
        System.out.println(two.value);
        System.out.println(a[0]);
        System.out.println(iterators());
        System.out.println(fastLoops());
        System.out.println(forwarding());
        System.out.println(arrayLoops());
        System.out.println(countedLoops());
        System.out.println(changingBranches());
        System.out.println(loopGuards());
    }
}
