package sun.nio.cs;

import java.io.IOException;
import java.io.InputStream;
import java.io.Reader;
import java.io.UnsupportedEncodingException;
import java.nio.charset.Charset;

// InputStreamReader 的 UTF-8 适配。复用 StringCoding.decode0，避免反射创建字符集提供者。
public final class StreamDecoder extends Reader {
    private InputStream source;
    private final byte[] bytes = new byte[4096];
    private int pending;
    private String text = "";
    private int offset;

    private StreamDecoder(InputStream source, Object lock) {
        super(lock);
        this.source = source;
    }

    public static StreamDecoder forInputStreamReader(InputStream in, Object lock, String name)
            throws UnsupportedEncodingException {
        if (name != null && !"UTF-8".equalsIgnoreCase(name) && !"UTF8".equalsIgnoreCase(name)) {
            throw new UnsupportedEncodingException(name);
        }
        return new StreamDecoder(in, lock);
    }

    public static StreamDecoder forInputStreamReader(InputStream in, Object lock, Charset charset)
            throws UnsupportedEncodingException {
        return forInputStreamReader(in, lock, charset.name());
    }

    public String getEncoding() { return source == null ? null : "UTF8"; }

    // 只保留末尾不完整的 UTF-8 序列。遇到 EOF 时交给 StringCoding 处理截断输入。
    private int trailingBytes(int size) {
        int start = size - 1;
        while (start >= 0 && (bytes[start] & 0xc0) == 0x80) start--;
        if (start < 0) return 0;
        int lead = bytes[start] & 255;
        int width = lead >= 0xf0 && lead <= 0xf4 ? 4
                : lead >= 0xe0 && lead < 0xf0 ? 3 : lead >= 0xc2 && lead < 0xe0 ? 2 : 1;
        return size - start < width ? size - start : 0;
    }

    private boolean fill() throws IOException {
        while (offset == text.length()) {
            int n = source.read(bytes, pending, bytes.length - pending);
            if (n == -1 && pending == 0) return false;
            if (n == 0) throw new IOException("InputStream returned zero bytes");
            int size = pending + Math.max(n, 0);
            pending = n == -1 ? 0 : trailingBytes(size);
            int complete = size - pending;
            if (complete == 0) continue;
            text = new String(bytes, 0, complete, "UTF-8");
            offset = 0;
            if (pending != 0) System.arraycopy(bytes, complete, bytes, 0, pending);
        }
        return true;
    }

    public int read(char[] dest, int start, int length) throws IOException {
        if (source == null) throw new IOException("Stream closed");
        if (dest == null) throw new NullPointerException();
        if (start < 0 || length < 0 || start > dest.length - length) throw new IndexOutOfBoundsException();
        if (length == 0) return 0;
        if (!fill()) return -1;
        int n = Math.min(length, text.length() - offset);
        text.getChars(offset, offset + n, dest, start);
        offset += n;
        return n;
    }

    public boolean ready() throws IOException {
        if (source == null) throw new IOException("Stream closed");
        return offset < text.length() || source.available() > 0;
    }

    public void close() throws IOException {
        InputStream in = source;
        source = null;
        if (in != null) in.close();
    }
}
