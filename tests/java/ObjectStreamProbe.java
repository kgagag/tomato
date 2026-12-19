package tomato.test;

import java.io.*;
import java.util.Arrays;
import java.util.Base64;

import static tomato.test.ObjectStreamTest.encode;
import static tomato.test.ObjectStreamTest.roundTrip;

// 默认 serialVersionUID 需要完整 Java 8 运行库中的 SHA 提供者。
public class ObjectStreamProbe {
    static class WithInitializer implements Serializable {
        static int counter = 1;
        String name = "番茄";
    }

    static class WithoutInitializer implements Serializable {
        int number = 42;
    }

    private static void checkFloatingArrays() throws IOException, ClassNotFoundException {
        // 超过对象流的 1024 字节缓冲区，第二批读写需要使用非零下标。
        float[] floats = new float[300];
        double[] doubles = new double[150];
        floats[0] = -0.0f;
        floats[256] = Float.intBitsToFloat(0x7fc01234);
        floats[299] = Float.NEGATIVE_INFINITY;
        doubles[0] = Double.POSITIVE_INFINITY;
        doubles[128] = Double.longBitsToDouble(0x7ff8000000001234L);
        doubles[149] = -1.25;
        float[] f = (float[]) roundTrip(floats);
        double[] d = (double[]) roundTrip(doubles);
        if (!Arrays.equals(floats, f) || !Arrays.equals(doubles, d)
                || Float.floatToRawIntBits(f[256]) != 0x7fc00000
                || Double.doubleToRawLongBits(d[128]) != 0x7ff8000000000000L) {
            throw new AssertionError("floating arrays");
        }
        emit("float", new float[]{-0.0f, f[256], f[299]});
        emit("double", new double[]{d[0], d[128], d[149]});
    }

    private static void checkRejectedObject() throws IOException {
        try {
            encode(new Object());
            throw new AssertionError("Object is not serializable");
        } catch (NotSerializableException expected) {
            System.out.println("@@stream/rejected=" + expected.getClass().getName());
        }
    }

    private static void emit(String key, Object value) throws IOException {
        System.out.println("@@stream/" + key + "=" + Base64.getEncoder().encodeToString(encode(value)));
    }

    public static void main(String[] args) throws Exception {
        emit("with-init", new WithInitializer());
        emit("without-init", new WithoutInitializer());
        checkFloatingArrays();
        checkRejectedObject();
    }
}
