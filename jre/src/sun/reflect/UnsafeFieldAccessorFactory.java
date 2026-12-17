package sun.reflect;

import java.lang.reflect.Field;
import java.lang.reflect.Modifier;

// 对应 JDK 8 ReflectionFactory 的入口。字段按 Tomato 解析出的偏移访问。
final class UnsafeFieldAccessorFactory implements FieldAccessor {
    private final Field field;
    private final boolean readOnly;

    private UnsafeFieldAccessorFactory(Field field, boolean override) {
        this.field = field;
        int flags = field.getModifiers();
        readOnly = Modifier.isFinal(flags) && (Modifier.isStatic(flags) || !override);
    }

    static FieldAccessor newFieldAccessor(Field field, boolean override) {
        return new UnsafeFieldAccessorFactory(field, override);
    }

    private static native Object read(Field field, Object obj);
    private static native void write(Field field, Object obj, Object value);

    public Object get(Object obj) {
        TomatoAccess.receiver(field.getDeclaringClass(), field.getModifiers(), obj);
        return read(field, obj);
    }

    public void set(Object obj, Object value) throws IllegalAccessException {
        TomatoAccess.receiver(field.getDeclaringClass(), field.getModifiers(), obj);
        if (readOnly) throw new IllegalAccessException("Cannot set final field");
        write(field, obj, TomatoAccess.convert(value, field.getType()));
    }

    private Object primitive(Object obj, Class<?> type) {
        if (!field.getType().isPrimitive()) throw new IllegalArgumentException();
        return TomatoAccess.convert(get(obj), type);
    }

    private void put(Object obj, Object value) throws IllegalAccessException {
        if (!field.getType().isPrimitive()) throw new IllegalArgumentException();
        set(obj, value);
    }

    public boolean getBoolean(Object obj) { return (Boolean) primitive(obj, boolean.class); }
    public byte getByte(Object obj) { return (Byte) primitive(obj, byte.class); }
    public char getChar(Object obj) { return (Character) primitive(obj, char.class); }
    public short getShort(Object obj) { return (Short) primitive(obj, short.class); }
    public int getInt(Object obj) { return (Integer) primitive(obj, int.class); }
    public long getLong(Object obj) { return (Long) primitive(obj, long.class); }
    public float getFloat(Object obj) { return (Float) primitive(obj, float.class); }
    public double getDouble(Object obj) { return (Double) primitive(obj, double.class); }

    public void setBoolean(Object obj, boolean v) throws IllegalAccessException { put(obj, v); }
    public void setByte(Object obj, byte v) throws IllegalAccessException { put(obj, v); }
    public void setChar(Object obj, char v) throws IllegalAccessException { put(obj, v); }
    public void setShort(Object obj, short v) throws IllegalAccessException { put(obj, v); }
    public void setInt(Object obj, int v) throws IllegalAccessException { put(obj, v); }
    public void setLong(Object obj, long v) throws IllegalAccessException { put(obj, v); }
    public void setFloat(Object obj, float v) throws IllegalAccessException { put(obj, v); }
    public void setDouble(Object obj, double v) throws IllegalAccessException { put(obj, v); }
}
