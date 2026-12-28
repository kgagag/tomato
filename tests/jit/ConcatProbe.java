// Compare UTF-16 contents, fresh result identity, visible builder state and deoptimization.
public final class ConcatProbe {
    static class Item {
        String name;
        int number;
        Item(String name, int number) { this.name = name; this.number = number; }
    }
    static final class Other extends Item { Other() { super("sub", -42); } }
    static volatile String suffix = "end";
    static final String[] PARTS = {"", "a", "中", "🍅", null};
    static int calls;

    static String appendPart(String prefix, int index) {
        return prefix + PARTS[index];
    }

    static String appendId(String prefix, int n) {
        return prefix + "id=" + n + ',';
    }

    static void growingStrings() {
        String actual = "";
        StringBuilder expected = new StringBuilder();
        for (int i = 0; i < 500; i++) {
            actual = appendId(actual, i);
            expected.append("id=").append(i).append(',');
        }
        if (!actual.contentEquals(expected)) throw new AssertionError("growing string");
        System.out.println(actual.hashCode());

        // Includes both sides of the previous limit and a result larger than the TLAB.
        for (int len : new int[]{255, 256, 257, 4097, 9001}) {
            char[] chars = new char[len - 7];
            java.util.Arrays.fill(chars, '\ud800');
            String prefix = new String(chars);
            String s = appendId(prefix, 123);
            if (s.length() != len || !s.startsWith(prefix) || !s.endsWith("id=123,"))
                throw new AssertionError("long prefix");
            PARTS[1] = prefix;
            String joined = appendPart("中", 1);
            if (joined.length() != prefix.length() + 1 || !joined.endsWith(prefix))
                throw new AssertionError("updated array");
        }
        PARTS[1] = null;
        if (!"xnull".equals(appendPart("x", 1))) throw new AssertionError("null part");
        try { appendPart("x", PARTS.length); throw new AssertionError("bounds"); }
        catch (ArrayIndexOutOfBoundsException expectedException) {}
    }

    static String path(String prefix, int index, char unit, String name) {
        return prefix + '.' + "(" + index + ")" + unit + name;
    }

    static String fields(Item item) {
        return "id:" + item.number + '/' + item.name;
    }

    static StringBuilder partial(String text, int n) {
        return new StringBuilder().append(text).append(n).append('!');
    }

    static String concat(String left, String right) {
        return left.concat(right);
    }

    static String indexed(String left, String[] values, Item item) {
        return left + values[item.number] + '!';
    }

    static String sized(int capacity, String text, int n) {
        return new StringBuilder(capacity).append(text).append("(").append(n).append(")").toString();
    }

    static StringBuilder sizedPartial(Item item) {
        return new StringBuilder(item.number).append(item.name).append("中").append("🍅");
    }

    static String sideEffect(int n) {
        calls++;
        if (n == -1) throw new IllegalArgumentException();
        return suffix;
    }

    static String interrupted(String text, int n) {
        return text + n + ':' + sideEffect(n) + suffix;
    }

    static String branch(String text, boolean b) {
        return new StringBuilder().append(text).append(b ? 't' : 'f').append(suffix).toString();
    }

    static String existing(StringBuilder b, String text, int n) {
        return b.append(text).append(n).toString();
    }

    static void check(String text, int n, char unit, String name) {
        String actual = path(text, n, unit, name);
        StringBuilder reference = new StringBuilder(32);
        reference.append(text).append(".(").append(n).append(')').append(unit).append(name);
        if (!actual.contentEquals(reference) || actual == path(text, n, unit, name))
            throw new AssertionError("wrong result or identity");
        StringBuilder b = partial(text, n);
        reference = new StringBuilder(16);
        reference.append(text).append(n).append('!');
        if (b.capacity() != reference.capacity() || !b.toString().contentEquals(reference))
            throw new AssertionError("builder state");
        int size = b.length();
        String copy = b.toString();
        b.setLength(size + 1);
        if (b.charAt(size) != 0 || !copy.contentEquals(reference)) throw new AssertionError("shared buffer");
        System.out.println(actual.hashCode());
    }

    public static void main(String[] args) {
        int digest = 0;
        String[] suffixes = {"", "!", "🍅", new String(new char[260])};
        String[] values = {"a", null, "中", "🍅"};
        Item item = new Item("value", 73);
        StringBuilder b = new StringBuilder();
        for (int i = 0; i < 18000; i++) {
            item.number = i;
            b.setLength(0);
            b.append('x');
            digest += path("agent", i, '.', item.name).hashCode();
            digest += appendId("key", i == 9000 ? Integer.MIN_VALUE : i - 9000).hashCode();
            digest += appendPart("part", i % PARTS.length).hashCode();
            digest += concat(item.name, "🍅").hashCode();
            String suffixText = suffixes[i & 3];
            String joined = item.name.concat(suffixText);
            if ((joined == item.name) != suffixText.isEmpty()) throw new AssertionError("hot identity");
            digest += joined.length();
            digest += concat("x", item.name).length();
            digest += fields(item).hashCode();
            // Exercise both call sites before the outer loop can inline the constructor.
            digest += sized(i & 31, "item", i).hashCode();
            digest += sized(0, null, -i).length();
            item.number = i & 3;
            digest += indexed("part", values, item).hashCode();
            item.number = i & 31;
            digest += sizedPartial(item).capacity();
            digest += partial("text", i).length();
            digest += interrupted("part", i).hashCode();
            digest += branch("left", (i & 1) == 0).hashCode();
            digest += existing(b, "added", i).hashCode();
        }
        System.out.println(digest);
        growingStrings();
        for (int n : new int[]{0, -1, 9, -10, 100, Integer.MIN_VALUE, Integer.MAX_VALUE}) {
            System.out.println(appendId("n", n));
            check(null, n, (char)0, null);
            // Construct the lone surrogate at runtime so this tests concatenation independently of class-file decoding.
            check("中\ud83c\udf45", n, '\ud800', new String(new char[]{'!', '\udfff'}));
        }
        for (int len : new int[]{0, 15, 16, 17, 33, 34, 35, 70, 250, 251, 252, 256, 257, 1024}) {
            char[] s = new char[len];
            java.util.Arrays.fill(s, 'a');
            check(new String(s), 0, '\uffff', "");
        }
        String left = new String("prefix");
        if (concat(left, new String("")) != left || concat("", left) == left)
            throw new AssertionError("concat identity");
        for (int len : new int[]{0, 1, 249, 250, 251, 2048}) {
            char[] units = new char[len];
            java.util.Arrays.fill(units, '\ud800');
            System.out.println(concat(left, new String(units)).hashCode());
        }
        try { concat(null, ""); throw new AssertionError("null receiver"); }
        catch (NullPointerException expected) {}
        try { concat(left, null); throw new AssertionError("null suffix"); }
        catch (NullPointerException expected) {}
        for (int capacity : new int[]{0, 1, 2, 4, 5, 6, 15, 16, 255, 256, 257, 1024}) {
            StringBuilder result = sizedPartial(new Item("abc", capacity));
            System.out.println(result.capacity() + ":" + result.toString().hashCode());
            System.out.println(sized(capacity, null, Integer.MIN_VALUE));
        }
        try { sized(-1, "x", 0); throw new AssertionError("negative capacity"); }
        catch (NegativeArraySizeException expected) {}
        try { sizedPartial(null); throw new AssertionError("null capacity receiver"); }
        catch (NullPointerException expected) {}
        for (int index : new int[]{-1, values.length}) {
            item.number = index;
            try { indexed("x", values, item); throw new AssertionError("bounds"); }
            catch (ArrayIndexOutOfBoundsException expected) {}
        }
        item.number = 0;
        try { indexed("x", null, item); throw new AssertionError("null array"); }
        catch (NullPointerException expected) {}
        try { indexed("x", values, null); throw new AssertionError("null index receiver"); }
        catch (NullPointerException expected) {}
        values[0] = "updated";
        System.out.println(indexed("after", values, item));
        System.out.println(fields(new Other()));
        try { fields(null); throw new AssertionError("null field"); }
        catch (NullPointerException expected) {}
        suffix = "changed";
        try { interrupted("part", -1); throw new AssertionError("missing throw"); }
        catch (IllegalArgumentException expected) {}
        System.out.println(interrupted("part", 7));
        if (calls != 18002) throw new AssertionError("duplicated call");
        System.out.println(branch(null, false));
    }
}
