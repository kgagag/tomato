// The differential runner edits selected instructions after javac has checked the source.
public class OperandProbe {
    interface Call { int apply(long x, double y, long[] z); }
    interface Mock {}
    static class Impl implements Call {
        public int apply(long x, double y, long[] z) { return (int) (x + y + z.length); }
    }

    String label;
    boolean flag;
    byte small;
    static boolean ready;
    static short number;
    static char letter;

    String text() { return null; }
    static boolean asBoolean() { return true; }
    static byte asByte(int n) { return (byte) n; }
    static short asShort(int n) { return (short) n; }
    static char asChar(int n) { return (char) n; }
    static String echo(String s) { return s; }
    static int identity(int n) { return n; }

    public static void main(String[] args) {
        OperandProbe p = new OperandProbe();
        p.text();
        boolean[] bits = new boolean[1];
        bits[0] = true;
        p.label = null;
        echo(null);
        p.flag = true;
        ready = true;
        int n = 65535;
        p.small = (byte) n;
        number = (short) n;
        letter = (char) -n;
        Call call = new Impl();
        int result = call.apply(1L, 1.0, new long[2]);
        int arg = identity(5);
        boolean returned = asBoolean();
        System.out.println(bits[0] ? 1 : 0);
        System.out.println(returned ? 1 : 0);
        System.out.println(p.flag ? 1 : 0);
        System.out.println(ready ? 1 : 0);
        System.out.println((int) p.small);
        System.out.println((int) number);
        System.out.println((int) letter);
        System.out.println((int) asByte(n));
        System.out.println((int) asShort(n));
        System.out.println((int) asChar(-n));
        System.out.println(result);
        System.out.println(arg);
    }
}
