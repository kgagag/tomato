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
    static void clocks() {
        long time = System.nanoTime();
        if (System.currentTimeMillis() <= 0 || System.nanoTime() < time) throw new Error();
    }
    public static void main(String[] args) throws Exception {
        lookupChecks();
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
