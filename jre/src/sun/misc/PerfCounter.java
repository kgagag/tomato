package sun.misc;

// JDK 8 将这些计数写入 HotSpot 的共享内存。Tomato 在当前 VM 内保留计数。
public final class PerfCounter {
    private final String name;
    private long value;

    private PerfCounter(String name) { this.name = name; }
    static PerfCounter newPerfCounter(String name) { return new PerfCounter(name); }
    static PerfCounter newConstantPerfCounter(String name) { return new PerfCounter(name); }
    public synchronized long get() { return value; }
    public synchronized void set(long n) { value = n; }
    public synchronized void add(long n) { value += n; }
    public void increment() { add(1); }
    public void addTime(long nanos) { add(nanos); }
    public void addElapsedTimeFrom(long start) { add(System.nanoTime() - start); }
    public String toString() { return name + " = " + get(); }

    private static final PerfCounter zipFiles = new PerfCounter("sun.zip.zipFiles");
    private static final PerfCounter zipTime = new PerfCounter("sun.zip.zipFile.openTime");
    public static PerfCounter getZipFileCount() { return zipFiles; }
    public static PerfCounter getZipFileOpenTime() { return zipTime; }
}
