package java.lang.reflect;

import sun.reflect.TomatoAccess;

public final class Array {
    private Array() {}

    public static Object newInstance(Class<?> type, int length) {
        return newArray(type, length);
    }

    public static Object newInstance(Class<?> type, int... dimensions) {
        return multiNewArray(type, dimensions);
    }

    private static native Object newArray(Class<?> type, int length);
    private static native Object multiNewArray(Class<?> type, int[] dimensions);
    public static native int getLength(Object array);

    public static Object get(Object a, int i) {
        if (a instanceof Object[]) return ((Object[]) a)[i];
        if (a instanceof int[]) return ((int[]) a)[i];
        if (a instanceof long[]) return ((long[]) a)[i];
        if (a instanceof boolean[]) return ((boolean[]) a)[i];
        if (a instanceof byte[]) return ((byte[]) a)[i];
        if (a instanceof short[]) return ((short[]) a)[i];
        if (a instanceof char[]) return ((char[]) a)[i];
        if (a instanceof float[]) return ((float[]) a)[i];
        if (a instanceof double[]) return ((double[]) a)[i];
        if (a == null) throw new NullPointerException();
        throw new IllegalArgumentException();
    }

    public static void set(Object a, int i, Object value) {
        if (a instanceof Object[]) {
            try {
                ((Object[]) a)[i] = value;
            } catch (ArrayStoreException e) {
                throw new IllegalArgumentException("Wrong array component type");
            }
            return;
        }
        if (i >= getLength(a) || i < 0) throw new ArrayIndexOutOfBoundsException(i);
        Object v = TomatoAccess.convert(value, a.getClass().getComponentType());
        if (a instanceof int[]) ((int[]) a)[i] = (Integer) v;
        else if (a instanceof long[]) ((long[]) a)[i] = (Long) v;
        else if (a instanceof boolean[]) ((boolean[]) a)[i] = (Boolean) v;
        else if (a instanceof byte[]) ((byte[]) a)[i] = (Byte) v;
        else if (a instanceof short[]) ((short[]) a)[i] = (Short) v;
        else if (a instanceof char[]) ((char[]) a)[i] = (Character) v;
        else if (a instanceof float[]) ((float[]) a)[i] = (Float) v;
        else if (a instanceof double[]) ((double[]) a)[i] = (Double) v;
        else throw new IllegalArgumentException();
    }

    private static Object primitive(Object a, int i, Class<?> type) {
        if (a instanceof Object[]) throw new IllegalArgumentException();
        return TomatoAccess.convert(get(a, i), type);
    }

    private static void put(Object a, int i, Object v) {
        if (a instanceof Object[]) throw new IllegalArgumentException();
        set(a, i, v);
    }

    public static boolean getBoolean(Object a, int i) { return (Boolean) primitive(a, i, boolean.class); }
    public static byte getByte(Object a, int i) { return (Byte) primitive(a, i, byte.class); }
    public static char getChar(Object a, int i) { return (Character) primitive(a, i, char.class); }
    public static short getShort(Object a, int i) { return (Short) primitive(a, i, short.class); }
    public static int getInt(Object a, int i) { return (Integer) primitive(a, i, int.class); }
    public static long getLong(Object a, int i) { return (Long) primitive(a, i, long.class); }
    public static float getFloat(Object a, int i) { return (Float) primitive(a, i, float.class); }
    public static double getDouble(Object a, int i) { return (Double) primitive(a, i, double.class); }

    public static void setBoolean(Object a, int i, boolean v) { put(a, i, v); }
    public static void setByte(Object a, int i, byte v) { put(a, i, v); }
    public static void setChar(Object a, int i, char v) { put(a, i, v); }
    public static void setShort(Object a, int i, short v) { put(a, i, v); }
    public static void setInt(Object a, int i, int v) { put(a, i, v); }
    public static void setLong(Object a, int i, long v) { put(a, i, v); }
    public static void setFloat(Object a, int i, float v) { put(a, i, v); }
    public static void setDouble(Object a, int i, double v) { put(a, i, v); }
}
