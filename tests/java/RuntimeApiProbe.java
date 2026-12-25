package tomato.test;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStreamWriter;
import java.lang.management.ManagementFactory;
import java.lang.management.RuntimeMXBean;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.security.AccessController;
import java.security.PrivilegedActionException;
import java.security.PrivilegedExceptionAction;
import java.security.SecureRandom;
import java.util.Arrays;
import java.util.Currency;
import java.util.Locale;
import java.util.TimeZone;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicIntegerArray;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicLongArray;
import java.util.concurrent.atomic.AtomicReference;
import java.util.concurrent.atomic.AtomicReferenceArray;
import java.util.concurrent.locks.ReentrantLock;
import java.util.zip.CRC32;

public class RuntimeApiProbe {
    public static class Bean {
        public Bean() {}
    }

    public interface Constants {
        int DEFAULT = -1;
        int HIGH = 8;
        boolean ENABLED = true;
        byte SMALL = -7;
        short SHORT = -1234;
        char LETTER = '中';
        long ID = 4294967297L;
        float RATIO = 1.5f;
        double AMOUNT = -4.25;
        String NAME = "常量";
    }

    // 直接使用常量会被 javac 内联，反射才能检查 JVM 实际写入的字段值。
    private static void constants() throws ReflectiveOperationException {
        Class<?> c = Constants.class;
        check("intConstants", c.getField("DEFAULT").getInt(null) == -1 && c.getField("HIGH").getInt(null) == 8);
        check("narrowConstants", c.getField("ENABLED").getBoolean(null)
                && c.getField("SMALL").getByte(null) == -7 && c.getField("SHORT").getShort(null) == -1234
                && c.getField("LETTER").getChar(null) == '中');
        check("numericConstants", c.getField("ID").getLong(null) == 4294967297L
                && c.getField("RATIO").getFloat(null) == 1.5f && c.getField("AMOUNT").getDouble(null) == -4.25);
        check("stringConstant", c.getField("NAME").get(null) == "常量");
    }

    private static void check(String name, boolean ok) {
        if (!ok) throw new AssertionError(name);
        System.out.println("@@runtime/" + name + "=true");
    }

    private static void atomics() {
        AtomicLong counter = new AtomicLong(0xffffffffL);
        check("increment64", counter.incrementAndGet() == 0x100000000L);
        check("cas64", !counter.compareAndSet(0, 1) && counter.compareAndSet(0x100000000L, -1));
        counter.lazySet(Long.MIN_VALUE);
        check("exchange64", counter.getAndSet(4) == Long.MIN_VALUE && counter.get() == 4);

        AtomicLongArray longs = new AtomicLongArray(3);
        longs.lazySet(1, 0x100000001L);
        check("longArray", longs.addAndGet(1, -2) == 0xffffffffL && longs.get(2) == 0);
        AtomicIntegerArray ints = new AtomicIntegerArray(2);
        check("intArray", ints.compareAndSet(1, 0, -1) && ints.get(1) == -1 && ints.get(0) == 0);

        Object value = new Object();
        AtomicReference<Object> ref = new AtomicReference<>();
        check("ref", ref.compareAndSet(null, value) && ref.getAndSet(null) == value);
        AtomicReferenceArray<Object> array = new AtomicReferenceArray<>(2);
        array.lazySet(1, value);
        check("refArray", !array.compareAndSet(1, new Object(), null)
                && array.compareAndSet(1, value, null) && array.get(0) == null && array.get(1) == null);
    }

    private static void encoding() throws IOException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        try (OutputStreamWriter writer = new OutputStreamWriter(bytes, StandardCharsets.UTF_8)) {
            writer.write("中🍅");
        }
        try (InputStreamReader reader = new InputStreamReader(
                new ByteArrayInputStream(bytes.toByteArray()), StandardCharsets.UTF_8)) {
            char[] chars = new char[3];
            for (int i = 0; i < chars.length; i++) chars[i] = (char) reader.read();
            check("charsetStream", "中🍅".equals(new String(chars)) && reader.read() == -1);
        }
        byte[] little = { -1, -2, 65, 0, 45, 78 };
        check("unicodeLittle", Arrays.equals("A中".getBytes("UnicodeLittle"), little)
                && "A中".equals(new String(little, 2, 4, StandardCharsets.UTF_16LE)));
        System.out.println("@@runtime/byteOrder=" + ByteOrder.nativeOrder());
        CRC32 crc = new CRC32();
        crc.update('1');
        crc.update("0123456789!".getBytes(StandardCharsets.US_ASCII), 2, 8);
        check("crc", crc.getValue() == 0xcbf43926L);
    }

    private static void runtimeData() {
        check("zone", TimeZone.getTimeZone("Asia/Shanghai").getOffset(0) == 8 * 3600000);
        check("currency", Currency.getInstance(Locale.CHINA).getNumericCode() == 156
                && Currency.getInstance(Locale.FRANCE).getCurrencyCode().equals("EUR")
                && Currency.getInstance("XAU").getDefaultFractionDigits() == -1);
    }

    private static void runtimeBean() {
        RuntimeMXBean vm = ManagementFactory.getRuntimeMXBean();
        check("pid", vm.getName().matches("[0-9]+@.+"));
        check("startupTime", vm.getStartTime() > 0 && vm.getStartTime() <= System.currentTimeMillis());
        check("uptime", vm.getUptime() >= 0);
        check("vmArguments", vm.getInputArguments().contains("-Xmx64m")
                && !vm.getInputArguments().contains("-Xmx12m"));
    }

    private static void directoryListing() throws IOException {
        File dir = new File("listing-test");
        File file = new File(dir, "子目录.txt");
        if (!dir.mkdir()) throw new IOException("mkdir");
        try {
            check("emptyDirectory", dir.list().length == 0);
            if (!file.createNewFile()) throw new IOException("createNewFile");
            check("listDirectory", Arrays.equals(dir.list(), new String[] {file.getName()}));
            check("listFile", file.list() == null);
        } finally {
            file.delete();
            dir.delete();
        }
    }

    public static void main(String[] args) throws Exception {
        // 不手动设置种子，覆盖 Java 8 第一次 nextBytes 时的系统初始化。
        SecureRandom random = SecureRandom.getInstance("SHA1PRNG");
        byte[] first = new byte[16], second = new byte[16];
        random.nextBytes(first);
        random.nextBytes(second);
        check("secureRandom", !Arrays.equals(first, second));

        atomics();
        encoding();
        runtimeData();
        runtimeBean();
        directoryListing();
        constants();
        AtomicInteger counter = new AtomicInteger(7);
        check("cas", !counter.compareAndSet(6, 0) && counter.compareAndSet(7, 9));
        check("increment", counter.incrementAndGet() == 10);
        ReentrantLock lock = new ReentrantLock();
        lock.lock();
        lock.lock();
        lock.unlock();
        check("reentry", lock.getHoldCount() == 1);
        lock.unlock();

        ClassLoader loader = Bean.class.getClassLoader();
        Thread.currentThread().setContextClassLoader(loader);
        check("inherit", new Thread().getContextClassLoader() == loader);
        try (InputStream in = loader.getResourceAsStream("tomato/test/RuntimeApiProbe.class")) {
            check("resource", in != null && in.read() == 0xca && in.read() == 0xfe);
        }
        check("absent", !loader.getResources("tomato/absent.properties").hasMoreElements());
        check("construct", Bean.class.newInstance() != Bean.class.newInstance());
        check("canonical", new File("absent/../rt.jar").getCanonicalFile().equals(new File("rt.jar").getCanonicalFile()));
        try {
            AccessController.doPrivileged((PrivilegedExceptionAction<Void>) () -> { throw new IOException(); });
            throw new AssertionError("checked");
        } catch (PrivilegedActionException e) {
            check("checked", e.getException() instanceof IOException);
        }
    }
}
