import java.util.HashMap;
import java.util.Arrays;

public class IntrinsicProbe {
    static class Point implements Cloneable {
        int x;
        Object ref;
        Point copy() throws CloneNotSupportedException { return (Point) super.clone(); }
    }
    static class Other {
        public boolean equals(Object x) { return x == null; }
        public int hashCode() { return 17; }
    }
    static int ints(int x, int n) {
        int a = Integer.numberOfLeadingZeros(x) * 101 + Integer.numberOfTrailingZeros(x);
        a = a * 31 + Integer.bitCount(x);
        a = a * 31 + Integer.reverse(x);
        a = a * 31 + Integer.reverseBytes(x);
        a = a * 31 + Integer.rotateLeft(x, n);
        a = a * 31 + Integer.rotateRight(x, n);
        return a + Math.abs(x) + Math.min(x,n) * 3 + Math.max(x,n);
    }
    static long longs(long x, int n) {
        long a = Long.numberOfLeadingZeros(x) * 101 + Long.numberOfTrailingZeros(x);
        a = a * 31 + Long.bitCount(x);
        a = a * 31 + Long.reverse(x);
        a = a * 31 + Long.reverseBytes(x);
        a = a * 31 + Long.rotateLeft(x, n);
        a = a * 31 + Long.rotateRight(x, n);
        return a + Math.abs(x) + Math.min(x,(long)n) * 3 + Math.max(x,(long)n);
    }
    static long floats(double x) {
        long a = Double.doubleToLongBits(Math.sqrt(x));
        a = a * 31 + Double.doubleToLongBits(Math.floor(x));
        a = a * 31 + Double.doubleToLongBits(Math.ceil(x));
        a = a * 31 + Double.doubleToLongBits(Math.rint(x));
        return a * 31 + Double.doubleToLongBits(StrictMath.sqrt(x));
    }
    static int arrays(int[] a, int[] b, int x) {
        Arrays.fill(a, x);
        System.arraycopy(a, 0, b, 0, a.length);
        if (!Arrays.equals(a,b)) throw new Error();
        if (a.length == 0) return 0;
        b[b.length-1]++;
        if (Arrays.equals(a,b)) throw new Error();
        System.arraycopy(b,0,b,1,b.length-1);
        return b[b.length-1];
    }
    static void small(byte[] b, char[] c, short[] s, boolean[] z, int x) {
        Arrays.fill(b,(byte)x);
        Arrays.fill(c,(char)x);
        Arrays.fill(s,(short)x);
        Arrays.fill(z,(x & 1) != 0);
        if (!Arrays.equals(b,b.clone()) || !Arrays.equals(c,c.clone()) ||
            !Arrays.equals(s,s.clone()) || !Arrays.equals(z,z.clone())) throw new Error();
    }
    static void wide(double[] d, float[] f, long[] l, int x) {
        Arrays.fill(d,Double.NaN);
        Arrays.fill(f,Float.NaN);
        Arrays.fill(l,(long)x);
        double[] other = d.clone();
        float[] next = f.clone();
        other[0] = Double.longBitsToDouble(0x7ff0000000000001L);
        next[0] = Float.intBitsToFloat(0x7fc00001);
        if (!Arrays.equals(d,other) || !Arrays.equals(f,next) || !Arrays.equals(l,l.clone())) throw new Error();
        other[0] = 0.0;
        d[0] = -0.0;
        next[0] = 0.0f;
        f[0] = -0.0f;
        if (Arrays.equals(d,other) || Arrays.equals(f,next)) throw new Error();
    }
    static int text(String s, int i) {
        int hash = s.hashCode();
        if (s.isEmpty()) return hash;
        return hash + s.length() + s.charAt(i) + s.hashCode();
    }
    static int objects(Object a, Object b) {
        int h = System.identityHashCode(a);
        if (h != System.identityHashCode(a) || a.getClass() != a.getClass()) throw new Error();
        return (a.equals(b) ? 1 : 0) + (a.hashCode() == h ? 2 : 0);
    }
    static int compare(String a, String b) {
        return a.equals(b) ? 99 : a.compareTo(b);
    }
    static int append(StringBuilder out, String s, int x) {
        out.append(s).append(x).append((char)x);
        return out.toString().hashCode() ^ out.capacity();
    }
    static int repeat(StringBuilder out, int n) {
        for (int i=0; i<n; i++) out.append("id=").append(i).append(',');
        return out.toString().hashCode();
    }
    static int chain(StringBuilder out, String s, int n) {
        if (out.append(s).append(n).append('中') != out) throw new AssertionError();
        return out.capacity() ^ out.toString().hashCode();
    }
    static void references(Object[] src) {
        Object[] copy = src.clone();
        if (copy == src || src[0] != copy[0] || src.getClass() != copy.getClass()) throw new Error();
    }
    static final class Key {
        static int hashes, comparisons;
        final int value;
        Key(int value) { this.value = value; }
        public int hashCode() { hashes++; return value; }
        public boolean equals(Object o) {
            comparisons++;
            return o instanceof Key && value == ((Key) o).value;
        }
    }
    static int lookup(HashMap<Key,Integer> map, Key key, int count) {
        int sum = 0;
        for (int i = 0; i < count; i++) sum += map.get(key);
        return sum;
    }
    static void lookupChecks() {
        HashMap<Key,Integer> map = new HashMap<>(16);
        Key a = new Key(1), b = new Key(17);
        map.put(a, 1);
        map.put(b, 2);
        for (int i=0; i<100; i++) {
            if (lookup(map, a, 200) != 200 || lookup(map, b, 200) != 400) throw new AssertionError();
        }
        map.put(a, 3);
        map.put(null, 4);
        if (lookup(map, a, 200) != 600 || lookup(map, null, 200) != 800) throw new AssertionError();
        map.put(a, null);
        try { lookup(map, a, 1); throw new AssertionError(); } catch (NullPointerException expected) {}
        Key.hashes = Key.comparisons = 0;
        if (lookup(map, new Key(17), 1) != 2 || Key.hashes != 1 || Key.comparisons != 1)
            throw new AssertionError("replayed key callback");
    }
    static Object write(HashMap<Object,Object> map, Object key, Object value) {
        return map.put(key, value);
    }

    static void fill(HashMap<Object,Object> map, Key[] keys) {
        for (Key key : keys) {
            if (map.put(key, key) != null) throw new AssertionError("insert");
        }
    }

    static void replace(HashMap<Object,Object> map, String[] keys, Object a, Object b) {
        for (int i = 0; i < 256; i++) {
            Object previous = map.put(keys[i & 3], (i & 4) == 0 ? a : b);
            if (previous != (i < 4 ? null : (i & 4) == 0 ? b : a)) throw new AssertionError("replace");
        }
    }

    static int sum(HashMap<String,Integer> map, String[] keys) {
        int sum = 0;
        for (String key : keys) sum += map.get(key);
        return sum;
    }

    static void chainChecks() {
        // Five thousand lookups cross the loop budget even without counting the links.
        HashMap<String,Integer> map = new HashMap<>(8192);
        String[] keys = new String[5000];
        for (int i = 0; i < keys.length; i++) {
            keys[i] = String.valueOf((char) (1 + 8 * i));
            map.put(keys[i], i);
        }
        int expected = keys.length * (keys.length - 1) / 2;
        for (int r = 0; r < 100; r++) {
            if (sum(map, keys) != expected) throw new AssertionError("chain budget");
        }
        System.gc();
        keys[4500] = new String(keys[4500].toCharArray());
        if (sum(map, keys) != expected) throw new AssertionError("chain fallback");
        map.remove(keys[4500]);
        try { sum(map, keys); throw new AssertionError("missing key"); }
        catch (NullPointerException expectedException) {}

        // Switch between identity, equal content, a real hash collision and a long string.
        String[] names = {"Aa", "BB", "奇数字", "abcd", new String(new char[65]).replace('\0', 'x')};
        for (int i = 0; i < names.length; i++) map.put(names[i], i + 1);
        int total = 0;
        for (int i = 0; i < keys.length; i++) {
            int index = i % names.length;
            keys[i] = i % 3 == 0 ? names[index] : new String(names[index].toCharArray());
            total += index + 1;
        }
        if (sum(map, keys) != total) throw new AssertionError("string key fallback");
    }

    static int matchCount(Object[] a, Object[] b) {
        int count = 0;
        for (int i = 0; i < a.length; i++) {
            Object x = a[i], y = b[i];
            if (x == y || (x != null && x.equals(y))) count++;
        }
        return count;
    }

    static void comparisonChecks() {
        Object[] a = new Object[256], b = new Object[256];
        Arrays.fill(a, "Aa");
        Arrays.fill(b, new String("Aa".toCharArray()));
        for (int i = 0; i < 100; i++) {
            if (matchCount(a, b) != a.length) throw new AssertionError("equal content");
        }
        b[2] = a[2];
        b[3] = "BB";
        a[4] = null;
        a[5] = b[5] = null;
        a[6] = new Key(7);
        b[6] = new Key(7);
        a[7] = b[7] = new Key(8);
        Key.comparisons = 0;
        if (matchCount(a, b) != a.length - 2 || Key.comparisons != 1)
            throw new AssertionError("replayed equals");
    }

    static void resizeChecks() {
        // Splitting bucket zero at capacity 16 must keep both subsequences in insertion order.
        int[] ids = {0, 16, 32, 48, 64, 80, 1, 2, 3, 4, 5, 6, 7};
        int[] order = {0, 32, 64, 1, 2, 3, 4, 5, 6, 7, 16, 48, 80};
        Key[] keys = new Key[ids.length];
        for (int i = 0; i < keys.length; i++) keys[i] = new Key(ids[i]);
        for (int r = 0; r < 120; r++) {
            HashMap<Object,Object> map = new HashMap<>(16);
            Key.hashes = 0;
            fill(map, keys);
            if (map.size() != keys.length || Key.hashes != keys.length) throw new AssertionError("rehash");
            if (r == 119) System.gc();
            int i = 0;
            for (Object k : map.keySet()) {
                if (((Key) k).value != order[i++] || map.get(k) != k) throw new AssertionError("chain split");
            }
            if (i != keys.length) throw new AssertionError("lost keys");
        }
        // Resizing a tree bin requires the original JDK split, including untreeification.
        HashMap<Object,Object> tree = new HashMap<>(64);
        for (int i = 0; i < 12; i++) tree.put(new Key(i * 64), i);
        for (int i = 1; i <= 40; i++) tree.put(new Key(i), i);
        for (int i = 0; i < 12; i++) {
            if ((Integer) tree.get(new Key(i * 64)) != i) throw new AssertionError("tree split");
        }
    }

    static void writeChecks() {
        HashMap<Object,Object> map = new HashMap<>(64);
        String[] names = {"Aa", "BB", "q", "a"};
        for (int i = 0; i < 200; i++) {
            map.clear();
            replace(map, names, names, map);
        }
        // Same bucket, distinct hashes. The ninth entry triggers treeification on Java 8.
        Key[] keys = new Key[16];
        for (int i = 0; i < keys.length; i++) keys[i] = new Key(i * 64);
        for (int round = 0; round < 20; round++) {
            map.clear();
            fill(map, keys);
            if (map.size() != keys.length) throw new AssertionError("size");
            for (Key key : keys) {
                if (write(map, new Key(key.value), keys) != key || map.get(key) != keys)
                    throw new AssertionError("tree");
            }
        }
        map.clear();
        Key key = keys[1];
        write(map, key, keys);
        Key.hashes = Key.comparisons = 0;
        if (write(map, new Key(key.value), null) != keys || Key.hashes != 1 || Key.comparisons != 1)
            throw new AssertionError("replayed put callback");

        // Independent char arrays, odd tails, hash collisions and the inline length boundary.
        for (int len : new int[] {0, 1, 2, 3, 63, 64, 65}) {
            char[] chars = new char[len];
            Arrays.fill(chars, '中');
            String a = new String(chars), b = new String(chars);
            if (write(map, a, keys) != null || write(map, b, key) != keys || map.get(a) != key)
                throw new AssertionError("equal keys " + len);
            if (len != 0) {
                chars[len - 1]++;
                String changed = new String(chars);
                if (a.equals(changed) || map.get(changed) != null) throw new AssertionError("tail");
            }
        }
        if (write(map, "Aa", keys) != null || write(map, "BB", key) != null
                || write(map, new String("BB".toCharArray()), null) != key || map.get("Aa") != keys)
            throw new AssertionError("hash collision");
    }

    static void clocks() {
        long time = System.nanoTime();
        if (System.currentTimeMillis() <= 0 || System.nanoTime() < time) throw new Error();
    }
    public static void main(String[] args) throws Exception {
        lookupChecks();
        writeChecks();
        resizeChecks();
        chainChecks();
        comparisonChecks();
        double[] data = {-0.0, 0.0, -1.1, 2.5, -3.5, 3.5, 0.1, Double.NaN, Double.POSITIVE_INFINITY};
        int[] values = {0,-1,1,7,31,32,63,64,65,Integer.MAX_VALUE,Integer.MIN_VALUE,0x671234ab};
        Point point = new Point();
        point.ref = new Object();
        long total = 0;
        for (int i=0; i<600; i++) {
            int x = values[i % values.length];
            total = total*31 + ints(x, i-100);
            total = total*31 + longs((long)x<<32, i-100);
            total = total*31 + floats(data[i % data.length]);
            total = total*31 + arrays(new int[i%9],new int[i%9],x);
            byte[] bytes = new byte[7];
            char[] chars = new char[9];
            short[] shorts = new short[3];
            boolean[] bools = new boolean[5];
            small(bytes,chars,shorts,bools,x);
            total += bytes[6]+chars[8]+shorts[2]+(bools[4]?1:0);
            wide(new double[3],new float[5],new long[2],x);
            total += text(new String(new char[]{0,(char)x,'中',0xd800,'!'}),i%5);
            total += text("\u0000",0)+text("",0);
            point.x = x;
            Point copy = point.copy();
            if (copy == point || copy.x != x || copy.ref != point.ref) throw new Error();
            total += objects(point, (i & 1) == 0 ? point : copy);
            total += compare("a\u0000中", (i & 1) == 0 ? "a\u0000中" : "a\uffff中");
            total += compare("🍅", (i & 1) == 0 ? "a" : "🍅!");
            total += append(new StringBuilder(i % 25), i % 4 == 0 ? null : "国", x);
            references(new String[] {"a"});
            references(new Object[][] {{point}});
            clocks();
            if (i % 100 == 0) System.gc();
        }
        for (int j=0; j<20; j++) total += repeat(new StringBuilder(4096), 500);
        for (int i=0; i<600; i++) {
            StringBuilder b = new StringBuilder(i % 32);
            b.append('!');
            total += chain(b, i % 3 == 0 ? null : "🍅", values[i % values.length]);
        }
        for (int len=63; len<=65; len++)
            total += chain(new StringBuilder(1), new String(new char[len]), Integer.MIN_VALUE);
        if (System.identityHashCode(null) != 0 || objects(new Other(),null) != 1) throw new Error();
        try { text("a",-1); throw new Error(); } catch (StringIndexOutOfBoundsException expected) {total++;}
        try { arrays(null,new int[2],0); throw new Error(); } catch (NullPointerException expected) {total++;}
        try { compare("a",null); throw new Error(); } catch (NullPointerException expected) {total++;}
        total += arrays(new int[65537],new int[65537],77);
        System.out.println(total);
    }
}
