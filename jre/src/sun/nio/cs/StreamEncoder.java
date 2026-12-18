package sun.nio.cs;

import java.io.IOException;
import java.io.OutputStream;
import java.io.UnsupportedEncodingException;
import java.nio.charset.Charset;
import java.io.Writer;

// OutputStreamWriter 的 UTF-8 适配，复用 StringCoding.encode0。
public final class StreamEncoder extends Writer {
    private OutputStream out;
    private final char[] buffer = new char[1024];
    private int used;

    private StreamEncoder(OutputStream out, Object lock) {
        super(lock);
        this.out = out;
    }

    public static StreamEncoder forOutputStreamWriter(OutputStream out, Object lock, String name)
            throws UnsupportedEncodingException {
        if (name != null && !"UTF-8".equalsIgnoreCase(name) && !"UTF8".equalsIgnoreCase(name)) {
            throw new UnsupportedEncodingException(name);
        }
        return new StreamEncoder(out, lock);
    }

    public static StreamEncoder forOutputStreamWriter(OutputStream out, Object lock, Charset charset)
            throws UnsupportedEncodingException {
        return forOutputStreamWriter(out, lock, charset.name());
    }

    public String getEncoding() { return out == null ? null : "UTF8"; }

    public void write(char[] chars, int off, int len) throws IOException {
        if (out == null) throw new IOException("Stream closed");
        if (chars == null) throw new NullPointerException();
        if (off < 0 || len < 0 || off > chars.length - len) throw new IndexOutOfBoundsException();
        while (len > 0) {
            int n = Math.min(buffer.length - used, len);
            System.arraycopy(chars, off, buffer, used, n);
            used += n;
            off += n;
            len -= n;
            if (used == buffer.length) flushBuffer();
        }
    }

    private void drain(boolean end) throws IOException {
        if (out == null) throw new IOException("Stream closed");
        int n = used;
        // flush 不能把分两次写入的代理对拆开。close 才替换最后一个未配对的高代理项。
        if (!end && n > 0 && Character.isHighSurrogate(buffer[n - 1])) n--;
        if (n > 0) {
            byte[] bytes = new String(buffer, 0, n).getBytes("UTF-8");
            out.write(bytes, 0, bytes.length);
            used -= n;
            if (used > 0) buffer[0] = buffer[n];
        }
    }

    public void flushBuffer() throws IOException { drain(false); }

    public void flush() throws IOException {
        flushBuffer();
        out.flush();
    }

    public void close() throws IOException {
        if (out == null) return;
        try {
            drain(true);
        } finally {
            OutputStream target = out;
            out = null;
            target.close();
        }
    }
}
