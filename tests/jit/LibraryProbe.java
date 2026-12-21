import java.util.HashMap;
import java.util.Map;

final class LibraryProbe {
    // Warm up a real call site, then pass different keys, implementations and values.
    static int sum(HashMap<Object, Integer> map, Object[] keys) {
        int total = 0;
        for (int i = 0; i < keys.length; i++) total += map.get(keys[i]);
        return total;
    }

    static Integer lookup(Map<Object, Integer> map, Object key) {
        return map.get(key);
    }

    static final class OverrideMap extends HashMap<Object, Integer> {
        public Integer get(Object key) { return 99; }
    }

    static final class Key {
        static int calls;
        public int hashCode() { calls++; return 3; }
        public boolean equals(Object other) { calls++; return other instanceof Key; }
    }

    static StringBuilder append(StringBuilder text, String word, int number, char unit) {
        return text.append("[").append(word).append(number).append(unit).append(']');
    }

    static int scan(String text) {
        int result = 0;
        for (int i = 0; i < text.length(); i++) result = result * 31 + text.charAt(i);
        return result;
    }

    static int unit(String text, int index) {
        return text.charAt(index);
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    static void run() {
        HashMap<Object, Integer> map = new HashMap<>();
        map.put("Aa", 1);
        map.put("BB", -1); // same hash as Aa
        map.put(1000, 42);
        map.put(null, 7);
        map.put("", 4);
        String copy = new String("BB");
        System.out.println(copy.hashCode());
        Object[] keys = {"Aa", copy, null, 1000};
        for (int i = 0; i < 5; i++) {
            System.out.println(sum(map, keys));
            System.out.println(lookup(map, copy));
        }
        System.out.println(lookup(map, "missing"));
        System.out.println(lookup(map, ""));
        System.out.println(lookup(map, null));
        map.put("Aa", null);
        System.out.println(lookup(map, "Aa"));
        System.out.println(lookup(new OverrideMap(), "Aa"));
        map.put(new Key(), 123);
        Key.calls = 0;
        System.out.println(lookup(map, new Key()));
        System.out.println(Key.calls);
        try { sum(map, keys); }
        catch (NullPointerException e) { System.out.println("unbox null"); }
        ((HashMap)map).put("Aa", "wrong");
        try { sum(map, keys); }
        catch (ClassCastException e) { System.out.println("bad value"); }
        try { lookup(null, "Aa"); }
        catch (NullPointerException e) { System.out.println("null receiver"); }

        // These 16 keys all hash to the same bucket. A large table allows treeification.
        HashMap<Object, Integer> collisions = new HashMap<>(128);
        String[] names = new String[16];
        for (int i = 0; i < names.length; i++) {
            String name = "";
            for (int bit = 0; bit < 4; bit++) name += (i & (1 << bit)) == 0 ? "Aa" : "BB";
            names[i] = name;
            collisions.put(name, i);
        }
        System.out.println(sum(collisions, names));
        System.out.println(lookup(collisions, names[15]));

        StringBuilder out = new StringBuilder(1);
        for (int i = 0; i < 150; i++) {
            String word = (i % 2 == 0) ? "汉字😀" : null;
            int n = i % 3 == 0 ? Integer.MIN_VALUE : i == 1 ? Integer.MAX_VALUE : i - 50;
            if (append(out, word, n, (char)(0xd800 + i)) != out) throw new AssertionError();
        }
        String result = out.toString();
        System.out.println(result.length());
        System.out.println(result.hashCode());
        for (int i = 0; i < 3; i++) {
            System.out.println(scan(result));
            System.out.println(unit(result, i));
        }
        try { unit(result, result.length()); }
        catch (StringIndexOutOfBoundsException e) { System.out.println("char bounds"); }
        try { unit(null, 0); }
        catch (NullPointerException e) { System.out.println("null text"); }
    }
}
