package java.io;

import java.util.Arrays;

// 单线程版缓冲流。保留 mark 到当前位置的字节，无需 AtomicReferenceFieldUpdater。
public class BufferedInputStream extends FilterInputStream {
    protected byte[] buf;
    protected int count;
    protected int pos;
    protected int markpos = -1;
    protected int marklimit;

    public BufferedInputStream(InputStream in) {
        this(in, 8192);
    }

    public BufferedInputStream(InputStream in, int size) {
        super(in);
        if (size <= 0) throw new IllegalArgumentException("Invalid buffer size");
        buf = new byte[size];
    }

    private void checkOpen() throws IOException {
        if (in == null) throw new IOException("Stream closed");
    }

    private boolean fill() throws IOException {
        if (markpos < 0) {
            pos = 0;
        } else if (pos == buf.length) {
            if (markpos > 0) {
                pos -= markpos;
                System.arraycopy(buf, markpos, buf, 0, pos);
                markpos = 0;
            } else if (pos >= marklimit) {
                markpos = -1;
                pos = 0;
            } else {
                buf = Arrays.copyOf(buf, (int) Math.min(2L * pos, marklimit));
            }
        }
        count = pos;
        int n = in.read(buf, pos, buf.length - pos);
        if (n <= 0) return false;
        count += n;
        return true;
    }

    public int read() throws IOException {
        checkOpen();
        if (pos >= count && !fill()) return -1;
        return buf[pos++] & 255;
    }

    public int read(byte[] dst, int off, int len) throws IOException {
        checkOpen();
        if (dst == null) throw new NullPointerException();
        if (len < 0 || off < 0 || off > dst.length - len) throw new IndexOutOfBoundsException();
        int read = 0;
        while (read < len) {
            if (pos >= count && !fill()) return read == 0 ? -1 : read;
            int n = Math.min(count - pos, len - read);
            System.arraycopy(buf, pos, dst, off + read, n);
            pos += n;
            read += n;
            if (read < len && in.available() == 0) break;
        }
        return read;
    }

    public long skip(long n) throws IOException {
        checkOpen();
        if (n <= 0) return 0;
        if (pos == count) {
            if (markpos < 0) return in.skip(n);
            if (!fill()) return 0;
        }
        int skipped = (int) Math.min(n, count - pos);
        pos += skipped;
        return skipped;
    }

    public int available() throws IOException {
        checkOpen();
        return (int) Math.min(Integer.MAX_VALUE, (long) in.available() + count - pos);
    }

    public boolean markSupported() { return true; }

    public void mark(int limit) {
        markpos = pos;
        marklimit = limit;
    }

    public void reset() throws IOException {
        checkOpen();
        if (markpos < 0) throw new IOException("Invalid mark");
        pos = markpos;
    }

    public void close() throws IOException {
        InputStream source = in;
        in = null;
        buf = null;
        if (source != null) source.close();
    }
}
