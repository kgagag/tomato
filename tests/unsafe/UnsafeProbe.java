import java.lang.reflect.Field;
import java.nio.ByteOrder;
import sun.misc.Unsafe;

public class UnsafeProbe {
    static final Unsafe U = unsafe();
    static int initialized;

    static Unsafe unsafe() {
        try {
            Field f = Unsafe.class.getDeclaredField("theUnsafe");
            f.setAccessible(true);
            return (Unsafe) f.get(null);
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(e);
        }
    }

    static void check(boolean ok, String name) {
        if (!ok) throw new AssertionError(name);
    }

    static long base(Object a) {
        return U.arrayBaseOffset(a.getClass());
    }

    static void arrays() {
        boolean[] z = new boolean[2];
        byte[] b = new byte[2];
        short[] s = new short[2];
        char[] c = new char[2];
        int[] i = new int[2];
        long[] j = new long[2];
        float[] f = new float[2];
        double[] d = new double[2];
        Object[] refs = new Object[2];
        U.putBooleanVolatile(z, base(z) + 1, true);
        U.putByte(b, base(b) + 1, (byte) -97);
        U.putShortVolatile(s, base(s) + 2, (short) -32100);
        U.putChar(c, base(c) + 2, '\uffff');
        U.putFloatVolatile(f, base(f) + 4, -0.0f);
        U.putDouble(d, base(d) + 8, -123.125);
        check(z[1] && U.getBoolean(z, base(z) + 1), "boolean");
        check(b[1] == -97 && U.getByteVolatile(b, base(b) + 1) == -97, "byte");
        check(s[1] == -32100 && U.getShort(s, base(s) + 2) == -32100, "short");
        check(c[1] == 65535 && U.getCharVolatile(c, base(c) + 2) == 65535, "char");
        check(Float.floatToRawIntBits(U.getFloat(f, base(f) + 4)) == Integer.MIN_VALUE, "float");
        check(U.getInt(f, base(f) + 4) == Integer.MIN_VALUE, "float bits");
        check(d[1] == -123.125 && U.getDoubleVolatile(d, base(d) + 8) == -123.125, "double");
        U.putBoolean(z, base(z), true);
        U.putByteVolatile(b, base(b), (byte) -1);
        U.putShort(s, base(s), Short.MIN_VALUE);
        U.putCharVolatile(c, base(c), '\u8000');
        U.putFloat(f, base(f), -2.5f);
        U.putDoubleVolatile(d, base(d), -1.5);
        U.putIntVolatile(i, base(i), -234);
        U.putLongVolatile(j, base(j), -456L);
        U.putObject(refs, base(refs), b);
        check(U.getBooleanVolatile(z, base(z)) && U.getByte(b, base(b)) == -1, "one byte");
        check(U.getShortVolatile(s, base(s)) == Short.MIN_VALUE && U.getChar(c, base(c)) == 32768, "two bytes");
        check(U.getFloatVolatile(f, base(f)) == -2.5f && U.getDouble(d, base(d)) == -1.5, "floating point");
        check(U.getIntVolatile(i, base(i)) == -234 && U.getLongVolatile(j, base(j)) == -456L, "volatile");
        check(U.getObjectVolatile(refs, base(refs)) == b, "reference read");
        U.putObjectVolatile(refs, base(refs), null);
        check(U.getObject(refs, base(refs)) == null, "reference clear");
        U.putOrderedInt(i, base(i) + 4, -1);
        U.putOrderedLong(j, base(j) + 8, 77L);
        long offset = base(refs) + U.arrayIndexScale(Object[].class);
        U.putOrderedObject(refs, offset, z);
        check(!U.compareAndSwapInt(i, base(i) + 4, 1, 33), "failed CAS");
        check(U.compareAndSwapInt(i, base(i) + 4, -1, 33) && i[1] == 33, "int CAS");
        check(U.compareAndSwapLong(j, base(j) + 8, 77L, -2L) && j[1] == -2L, "long CAS");
        check(U.compareAndSwapObject(refs, offset, z, s) && refs[1] == s, "reference CAS");
    }

    static void bytes() {
        boolean little = ByteOrder.nativeOrder() == ByteOrder.LITTLE_ENDIAN;
        byte[] b = {'0', '.', 0, 0, 0, 0, 0, 0, 0};
        long p = base(b);
        check(U.getShort(b, p) == (little ? 0x2e30 : 0x302e), "byte[] as short");
        U.putShort(b, p + 1, (short) -2);
        check(b[0] == '0' && b[1] == (little ? -2 : -1) && U.getShort(b, p + 1) == -2, "unaligned short");
        U.putLong(b, p + 1, 0x1122334455667788L);
        check(U.getLong(b, p + 1) == 0x1122334455667788L && b[8] == (byte)(little ? 0x11 : 0x88), "unaligned long");
        char[] c = new char[4];
        U.putInt(c, base(c), 0x0123fedc);
        check(c[0] == (little ? 0xfedc : 0x0123) && U.getInt(c, base(c)) == 0x0123fedc, "char[] as int");
        U.copyMemory(b, p, b, p + 1, 8);
        check(b[1] == '0' && b[2] == (byte)(little ? 0x88 : 0x11), "overlap");
    }

    static void buffers() {
        long p = U.allocateMemory(48);
        long q = U.allocateMemory(8);
        try {
            U.setMemory(p, 48, (byte) -3);
            U.putShort(p + 2, (short) -300);
            U.putChar(p + 4, '\ufffe');
            U.putFloat(p + 8, -0.125f);
            U.putDouble(p + 16, -1.25);
            U.putLong(p + 24, Long.MIN_VALUE);
            U.putAddress(p + 32, q);
            U.putInt(p + 44, 77);
            U.putInt(null, p + 40, -89);
            p = U.reallocateMemory(p, 64);
            check(U.getByte(p) == -3 && U.getShort(p + 2) == -300 && U.getChar(p + 4) == 65534, "narrow");
            check(U.getFloat(p + 8) == -0.125f && U.getDouble(p + 16) == -1.25, "floats");
            check(U.getLong(p + 24) == Long.MIN_VALUE && U.getInt(p + 40) == -89, "wide");
            check(U.getAddress(p + 32) == q && U.getInt(null, p + 40) == -89, "address");
            check(U.getInt(p + 44) == 77, "int");
            U.putByte(q, (byte) 20);
            check(U.getByte(q) == 20, "neighbor");
            int[] src = {3, -4, 5};
            int[] dst = new int[3];
            U.copyMemory(src, base(src), null, p, 12);
            U.copyMemory(null, p, dst, base(dst), 12);
            check(dst[0] == 3 && dst[1] == -4 && dst[2] == 5, "array copy");
            U.setMemory(dst, base(dst) + 4, 4, (byte) 0xff);
            check(dst[0] == 3 && dst[1] == -1 && dst[2] == 5, "array fill");
            p = U.reallocateMemory(p, 4);
            check(U.getInt(p) == 3, "shrink");
            p = U.reallocateMemory(p, 0);
            check(p == 0, "release");
        } finally {
            U.freeMemory(q);
            U.freeMemory(p);
        }
    }

    static class Bean {
        static { initialized++; }
        static int shared = 42;
        int number = 5;
    }

    static void classes() throws Exception {
        check(!U.shouldBeInitialized(int[].class) && !U.shouldBeInitialized(int.class), "simple class");
        check(U.shouldBeInitialized(Bean.class) && initialized == 0, "lazy class");
        U.ensureClassInitialized(Bean.class);
        check(!U.shouldBeInitialized(Bean.class) && initialized == 1, "init once");
        Bean instance = (Bean) U.allocateInstance(Bean.class);
        Field number = Bean.class.getDeclaredField("number");
        long off = U.objectFieldOffset(number);
        check(instance.number == 0 && U.compareAndSwapInt(instance, off, 0, 5), "no constructor");
        try {
            U.staticFieldBase(number);
            throw new AssertionError("instance field accepted as static");
        } catch (IllegalArgumentException expected) {
            // A field base is only defined for static fields.
        }
        Field field = Bean.class.getDeclaredField("shared");
        check(U.getInt(U.staticFieldBase(field), U.staticFieldOffset(field)) == 42, "static field");
    }

    static class Envelope {
        final int id;
        int payload;
        static volatile int sequence;
        volatile int ack;
        Envelope(int id) { this.id = id; }
    }

    static void publication() throws Exception {
        final Envelope box = new Envelope(1);
        long id = U.objectFieldOffset(Envelope.class.getDeclaredField("id"));
        check(!U.compareAndSwapInt(box, id, 2, 3), "failed final CAS");
        check(U.compareAndSwapInt(box, id, 1, 2) && U.getInt(box, id) == 2, "final CAS");
        Field field = Envelope.class.getDeclaredField("sequence");
        final Object base = U.staticFieldBase(field);
        final long seq = U.staticFieldOffset(field);
        final long ack = U.objectFieldOffset(Envelope.class.getDeclaredField("ack"));
        Thread writer = new Thread() {
            public void run() {
                for (int i = 1; i <= 1024; ++i) {
                    while (U.getIntVolatile(box, ack) != i - 1) Thread.yield();
                    box.payload = ~i;
                    U.storeFence();
                    if ((i & 1) == 0) U.putIntVolatile(base, seq, i);
                    else check(U.compareAndSwapInt(base, seq, i - 1, i), "static CAS");
                }
            }
        };
        writer.setDaemon(true);
        writer.start();
        for (int i = 1; i <= 1024; ++i) {
            while (Envelope.sequence != i) Thread.yield();
            U.loadFence();
            check(box.payload == ~i, "static publication");
            U.putOrderedInt(box, ack, i);
        }
        writer.join();
        check(box.ack == 1024, "ordered ack");
        System.out.println("tomato/test/UnsafePublication passed");
    }

    public static void main(String[] args) throws Exception {
        if (args.length > 0) {
            MonitorProbe.test();
            MonitorProbe.define(args[0]);
            return;
        }
        for (int i = 0; i < 32; ++i) {
            arrays();
            bytes();
            buffers();
        }
        System.out.println("arrays, bytes, buffers passed");
        classes();
        publication();
        check((U.addressSize() == 4 || U.addressSize() == 8) && U.pageSize() > 0, "layout");
        Exception mark = new Exception();
        try {
            U.throwException(mark);
            throw new AssertionError("throwException returned");
        } catch (Exception e) {
            check(e == mark, "exception identity");
        }
        U.unpark(Thread.currentThread());
        U.park(false, 0);
        U.loadFence();
        U.storeFence();
        U.fullFence();
        double[] load = {-1, -1, -1};
        int n = U.getLoadAverage(load, 3);
        check(n >= -1 && n <= 3, "load count");
        for (int i = 0; i < n; i++) check(load[i] >= 0, "load sample");
        System.out.println("classes, fences, load passed");
    }
}
