// Compare all output code units and verify recovery at the first observable instruction.
public final class DirectConcatProbe {
    static void store(Object[] out, int at, String a, String b, int n) {
        out[at] = a + ':' + n + '/' + b;
    }

    static void join(Object[] out, int at, String a, String b) {
        out[at] = a.concat(b);
    }

    static String reset(StringBuilder builder, String a, String b, int n) {
        builder.setLength(0);
        return builder.append(a).append(':').append(n).append('/').append(b).toString();
    }

    static String other(StringBuilder clear, StringBuilder target, String a, String b) {
        clear.setLength(0);
        return target.append(a).append(b).toString();
    }

    static void three(Object[] out, int at, String a, String middle, String b, int n) {
        out[at] = a + ':' + middle + n + '/' + b;
    }

    static void reuseStore(StringBuilder buf, String[] input, Object[] out, int count) {
        for (int i = 0; i < count; i++) {
            buf.setLength(0);
            out[i] = buf.append(input[i]).append(':').append(input[0]).append('/').append("end").toString();
        }
    }

    static int arrayLoop(String[] parts) {
        String[] input = {"first", "next", "last"};
        String[] out = new String[input.length];
        StringBuilder buf = new StringBuilder(256);
        int hash = 1;
        for (int i = 0; i < 4500; i++) {
            input[0] = parts[i % 130];
            input[1] = i % 13 == 0 ? null : parts[i % 15];
            reuseStore(buf, input, out, 3);
            if (!out[2].contentEquals(buf)) throw new AssertionError("stale builder");
            hash = 31 * hash + java.util.Arrays.hashCode(out);
            if (i == 2300) System.gc();
        }
        String[] alias = {"a", "b", "c"};
        reuseStore(buf, alias, alias, 3);
        System.out.println(java.util.Arrays.toString(alias));
        input[0] = "now";
        Object[] objects = new Object[3];
        reuseStore(buf, input, objects, 3);
        System.out.println(java.util.Arrays.toString(objects));
        try { reuseStore(buf, input, new Integer[1], 1); throw new AssertionError(); }
        catch (ArrayStoreException expected) {}
        if (!"now:now/end".contentEquals(buf)) throw new AssertionError("store order");
        try { reuseStore(buf, input, new String[2], 3); throw new AssertionError(); }
        catch (ArrayIndexOutOfBoundsException expected) {}
        if (!"last:now/end".contentEquals(buf)) throw new AssertionError("bounds order");
        try { reuseStore(buf, input, null, 1); throw new AssertionError(); }
        catch (NullPointerException expected) {}
        if (!"now:now/end".contentEquals(buf)) throw new AssertionError("null order");
        try { reuseStore(buf, new String[0], out, 1); throw new AssertionError(); }
        catch (ArrayIndexOutOfBoundsException expected) {}
        if (buf.length() != 0) throw new AssertionError("input order");
        reuseStore(null, null, null, 0);
        return hash;
    }

    public static void main(String[] args) {
        String[] parts = new String[259];
        for (int i = 0; i < parts.length; i++) {
            char[] chars = new char[i];
            for (int j = 0; j < chars.length; j++) chars[j] = (char)(i + 1097 * j);
            parts[i] = new String(chars);
        }
        String[] out = new String[128];
        StringBuilder builder = new StringBuilder(256);
        StringBuilder second = new StringBuilder();
        int hash = 1;
        for (int i = 0; i < 16000; i++) {
            int n = i % 100;
            String a = parts[i % 129], b = parts[(i / 129) % 129];
            int ix = i & 127;
            store(out, ix, a, b, n);
            String result = reset(builder, a, b, n);
            if (!result.equals(out[ix]) || result == out[ix] || !result.contentEquals(builder))
                throw new AssertionError(i);
            builder.setLength(0);
            builder.append('X');
            if (!result.equals(out[ix])) throw new AssertionError("aliased buffer");
            hash = 31 * hash + result.hashCode();
            three(out, ix, a, parts[i % 19], b, n);
            hash = 31 * hash + out[ix].hashCode();
            join(out, ix, a, b);
            if (b.isEmpty() != (out[ix] == a)) throw new AssertionError("concat identity");
            hash = 31 * hash + out[ix].hashCode();
            second.setLength(0);
            hash += other(builder, second, a, b).hashCode();
        }
        System.out.println(hash);
        System.out.println(arrayLoop(parts));
        three(out, 0, "A", null, "B", 10);
        System.out.println(out[0]);
        for (int i = 249; i <= 258; i++) {
            three(out, 0, "", parts[i], "z", 13);
            System.out.println(out[0].hashCode());
        }
        for (int i = 0; i < parts.length; i++) {
            String a = parts[i], b = parts[258-i];
            store(out, 0, a, b, i);
            join(out, 1, a, b);
            System.out.println(out[0].hashCode() + " " + out[1].hashCode());
        }
        StringBuilder small = new StringBuilder(0);
        String s = reset(small, null, "end", Integer.MIN_VALUE);
        if (!s.contentEquals(small)) throw new AssertionError("growth");
        System.out.println(s + " " + small.capacity());
        System.out.println(other(builder, small, "1", "2"));
        Object[] objects = new Object[1];
        store(objects, 0, "a", null, 9);
        System.out.println(objects[0]);
        try { store(new Integer[1], 0, "a", "b", 1); throw new AssertionError(); }
        catch (ArrayStoreException expected) {}
        try { join(new Integer[1], 0, "a", "b"); throw new AssertionError(); }
        catch (ArrayStoreException expected) {}
        try { join(out, -1, "a", null); throw new AssertionError(); }
        catch (NullPointerException expected) {}
        try { store(out, 128, "a", "b", 42); throw new AssertionError(); }
        catch (ArrayIndexOutOfBoundsException expected) {}
        try { store(null, 0, "a", "b", 42); throw new AssertionError(); }
        catch (NullPointerException expected) {}
        System.out.println(java.util.Arrays.hashCode(out));
    }
}
