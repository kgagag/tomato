package tomato.test;

import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;

public class NativeCallTest {
    private static native int missing(long value, double scale);
    public native Object missing(Object value);
    private static native void registerNatives();

    private static int invokeMissing() {
        return 1 + missing(42L, 0.5);
    }

    private static int print20240503(int value) { return value + 1; }

    public static int testMissingStatic() {
        int state = 0;
        try {
            try {
                return invokeMissing();
            } finally {
                state++;
            }
        } catch (UnsatisfiedLinkError expected) {
            return state == 1 ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static int testMissingVirtual() {
        NativeCallTest obj = new NativeCallTest();
        try {
            obj.missing(obj);
        } catch (LinkageError expected) {
            return expected instanceof UnsatisfiedLinkError ? Result.SUCCESS : Result.FAILED;
        }
        return Result.FAILED;
    }

    public static int testReservedNames() {
        try {
            registerNatives();
        } catch (UnsatisfiedLinkError expected) {
            return print20240503(8) == 9 ? Result.SUCCESS : Result.FAILED;
        }
        return Result.FAILED;
    }

    public static int testNativeReturn() {
        int n = 5;
        double value = Double.longBitsToDouble(Double.doubleToRawLongBits(-3.25));
        float small = Float.intBitsToFloat(Float.floatToRawIntBits(1.5f));
        return n + value * 2 + small == 0.0 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testMissingVirtualHandle() {
        try {
            // String 有 substring(int)，没有 substring(long)。
            MethodHandles.lookup().findVirtual(String.class, "substring",
                    MethodType.methodType(String.class, long.class));
        } catch (NoSuchMethodException expected) {
            return Result.SUCCESS;
        } catch (IllegalAccessException wrongException) {
            return Result.FAILED;
        }
        return Result.FAILED;
    }

    public static void main(String[] args) {
        Result.check("NativeCallTest", testMissingStatic(), "testMissingStatic");
        Result.check("NativeCallTest", testMissingVirtual(), "testMissingVirtual");
        Result.check("NativeCallTest", testReservedNames(), "testReservedNames");
        Result.check("NativeCallTest", testNativeReturn(), "testNativeReturn");
        Result.check("NativeCallTest", testMissingVirtualHandle(), "testMissingVirtualHandle");
    }
}
