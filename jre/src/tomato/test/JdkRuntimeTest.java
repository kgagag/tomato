package tomato.test;

import java.io.ByteArrayOutputStream;
import java.io.OutputStreamWriter;
import java.lang.reflect.Array;
import java.lang.reflect.InvocationTargetException;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Random;
import java.util.concurrent.ConcurrentHashMap;

public class JdkRuntimeTest {
    public static int testThread() throws InterruptedException {
        InheritableThreadLocal<String> value = new InheritableThreadLocal<>();
        value.set("parent");
        String[] result = new String[1];
        Thread child = new Thread(() -> result[0] = value.get());
        value.remove();
        child.start();
        child.join();
        return "parent".equals(result[0]) && child.getThreadGroup() == null
                && Thread.currentThread().getPriority() == Thread.NORM_PRIORITY
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testMap() throws InterruptedException {
        ConcurrentHashMap<String, Integer> map = new ConcurrentHashMap<>();
        Runnable add = () -> {
            for (int i = 0; i < 100; i++) map.merge("count", 1, Integer::sum);
        };
        Thread a = new Thread(add);
        Thread b = new Thread(add);
        a.start();
        b.start();
        a.join();
        b.join();
        return map.mappingCount() == 1 && map.get("count") == 200 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testRandom() {
        Random random = new Random(42);
        int[] actual = new Random(42).ints(8).toArray();
        for (int n : actual) if (n != random.nextInt()) return Result.FAILED;
        return actual.length == 8 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testEncoding() throws java.io.IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        try (OutputStreamWriter writer = new OutputStreamWriter(out, StandardCharsets.UTF_16BE)) {
            writer.write("A中");
        }
        return Arrays.equals(out.toByteArray(), new byte[]{0, 65, 78, 45}) ? Result.SUCCESS : Result.FAILED;
    }

    public static int testArray() {
        double[] a = new double[2];
        Array.setLong(a, 0, -123L);
        Array.set(a, 1, Character.valueOf('\uffff'));
        try {
            Array.getInt(a, 0);
            return Result.FAILED;
        } catch (IllegalArgumentException expected) {
            return a[0] == -123 && Array.getDouble(a, 1) == 65535 ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static class Target {
        public Target(int n) {
            if (n < 0) throw new IllegalArgumentException("negative");
        }
    }

    public static int testConstructor() {
        try {
            Target.class.getConstructor(int.class).newInstance((byte) -1);
        } catch (InvocationTargetException e) {
            e.addSuppressed(new IllegalStateException());
            return e.getSuppressed().length == 1 && e.getStackTrace().length > 0
                    && e.getCause() instanceof IllegalArgumentException && "negative".equals(e.getCause().getMessage())
                    ? Result.SUCCESS : Result.FAILED;
        } catch (ReflectiveOperationException e) {
            return Result.FAILED;
        }
        return Result.FAILED;
    }

    public static void main(String[] args) throws Exception {
        Result.check("JdkRuntimeTest", testThread(), "testThread");
        Result.check("JdkRuntimeTest", testMap(), "testMap");
        Result.check("JdkRuntimeTest", testRandom(), "testRandom");
        Result.check("JdkRuntimeTest", testEncoding(), "testEncoding");
        Result.check("JdkRuntimeTest", testArray(), "testArray");
        Result.check("JdkRuntimeTest", testConstructor(), "testConstructor");
    }
}
