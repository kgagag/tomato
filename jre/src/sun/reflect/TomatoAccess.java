package sun.reflect;

import java.lang.reflect.Constructor;
import java.lang.reflect.Executable;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;

// 保留 JDK 的访问权限检查和委托类，单线程解释器始终走 Native 入口，不生成访问器字节码。
public final class TomatoAccess {
    private TomatoAccess() {}

    static void receiver(Class<?> owner, int flags, Object obj) {
        if (Modifier.isStatic(flags)) return;
        if (obj == null) throw new NullPointerException();
        if (!owner.isInstance(obj)) throw new IllegalArgumentException("Wrong receiver");
    }

    // 反射允许拆箱和基本类型拓宽，不允许缩窄、拆空引用或把布尔当整数。
    public static Object convert(Object value, Class<?> type) {
        if (!type.isPrimitive()) {
            if (value == null || type.isInstance(value)) return value;
        } else if (type == boolean.class && value instanceof Boolean
                || type == char.class && value instanceof Character
                || type == byte.class && value instanceof Byte) {
            return value;
        } else {
            if (type == short.class && (value instanceof Byte || value instanceof Short)) {
                return ((Number) value).shortValue();
            }
            if (value instanceof Character) value = (int) (Character) value;
            boolean integral = value instanceof Integer || value instanceof Byte || value instanceof Short;
            if (type == int.class && integral) return ((Number) value).intValue();
            integral |= value instanceof Long;
            if (type == long.class && integral) return ((Number) value).longValue();
            boolean real = integral || value instanceof Float;
            if (type == float.class && real) return ((Number) value).floatValue();
            if (type == double.class && (real || value instanceof Double)) return ((Number) value).doubleValue();
        }
        throw new IllegalArgumentException("Wrong argument type");
    }

    static Object[] arguments(Executable target, Object[] args) {
        Class<?>[] types = target.getParameterTypes();
        if (types.length != (args == null ? 0 : args.length)) throw new IllegalArgumentException("Wrong arity");
        Object[] converted = new Object[types.length];
        for (int i = 0; i < types.length; i++) converted[i] = convert(args[i], types[i]);
        return converted;
    }

    // 目标方法在原调用栈上运行，使用匹配的返回指令，再交给 javac 自动装箱。
    static native Object allocate(Class<?> type);
    static native void callVoid(Executable target, Object obj, Object[] args);
    static native Object callObject(Executable target, Object obj, Object[] args);
    static native int callInt(Executable target, Object obj, Object[] args);
    static native long callLong(Executable target, Object obj, Object[] args);
    static native float callFloat(Executable target, Object obj, Object[] args);
    static native double callDouble(Executable target, Object obj, Object[] args);
}

final class NativeMethodAccessorImpl extends MethodAccessorImpl {
    private final Method method;

    NativeMethodAccessorImpl(Method method) { this.method = method; }
    void setParent(DelegatingMethodAccessorImpl parent) {}

    public Object invoke(Object obj, Object[] args) throws InvocationTargetException {
        TomatoAccess.receiver(method.getDeclaringClass(), method.getModifiers(), obj);
        Object[] values = TomatoAccess.arguments(method, args);
        Class<?> result = method.getReturnType();
        try {
            if (!result.isPrimitive()) return TomatoAccess.callObject(method, obj, values);
            if (result == void.class) {
                TomatoAccess.callVoid(method, obj, values);
                return null;
            }
            if (result == long.class) return TomatoAccess.callLong(method, obj, values);
            if (result == double.class) return TomatoAccess.callDouble(method, obj, values);
            if (result == float.class) return TomatoAccess.callFloat(method, obj, values);
            int n = TomatoAccess.callInt(method, obj, values);
            if (result == boolean.class) return n != 0;
            if (result == byte.class) return (byte) n;
            if (result == char.class) return (char) n;
            if (result == short.class) return (short) n;
            return n;
        } catch (Throwable t) {
            throw new InvocationTargetException(t);
        }
    }
}

final class NativeConstructorAccessorImpl extends ConstructorAccessorImpl {
    private final Constructor<?> constructor;

    NativeConstructorAccessorImpl(Constructor<?> constructor) { this.constructor = constructor; }
    void setParent(DelegatingConstructorAccessorImpl parent) {}

    public Object newInstance(Object[] args) throws InvocationTargetException, InstantiationException {
        Class<?> type = constructor.getDeclaringClass();
        if (Modifier.isAbstract(type.getModifiers())) throw new InstantiationException();
        Object[] values = TomatoAccess.arguments(constructor, args);
        Object obj = TomatoAccess.allocate(type);
        try {
            TomatoAccess.callVoid(constructor, obj, values);
            return obj;
        } catch (Throwable t) {
            throw new InvocationTargetException(t);
        }
    }
}
