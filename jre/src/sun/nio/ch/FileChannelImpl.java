package sun.nio.ch;

import java.io.*;
import java.nio.ByteBuffer;
import java.nio.MappedByteBuffer;
import java.nio.channels.*;
import java.nio.file.*;
import java.util.Set;
import static java.nio.file.StandardOpenOption.*;

// 普通文件共享 FileDescriptor 和流的位置，数据读写沿用现有的阻塞 IO。
public final class FileChannelImpl extends FileChannel {
    private final FileDescriptor fd;
    private final FileInputStream input;
    private final FileOutputStream output;
    private final boolean append;

    private FileChannelImpl(FileDescriptor fd, FileInputStream in, FileOutputStream out, boolean append) {
        this.fd = fd;
        this.input = in;
        this.output = out;
        this.append = append;
    }

    public static FileChannel open(FileDescriptor fd, String path, boolean read, boolean write, Object parent) {
        return open(fd, path, read, write, false, parent);
    }

    public static FileChannel open(FileDescriptor fd, String path, boolean read, boolean write,
                                   boolean append, Object parent) {
        return new FileChannelImpl(fd, read ? (FileInputStream) parent : null,
                write ? (FileOutputStream) parent : null, append);
    }

    private static native int open0(FileDescriptor fd, String path, boolean read, boolean write,
            boolean append, boolean create, boolean exclusive, boolean truncate) throws IOException;
    private native long position0() throws IOException;
    private native void seek0(long offset) throws IOException;
    private native long size0() throws IOException;
    private native void truncate0(long length) throws IOException;

    public static FileChannel openFile(String path, Set<? extends OpenOption> options) throws IOException {
        for (OpenOption option : options) {
            if (option == null) throw new NullPointerException();
            if (option != READ && option != WRITE && option != APPEND && option != CREATE
                    && option != CREATE_NEW && option != TRUNCATE_EXISTING && option != SPARSE)
                throw new UnsupportedOperationException(option.toString());
        }
        boolean append = options.contains(APPEND);
        boolean write = append || options.contains(WRITE);
        boolean read = !write || options.contains(READ);
        boolean truncate = write && options.contains(TRUNCATE_EXISTING);
        if (append && (read || truncate)) throw new IllegalArgumentException();
        FileDescriptor fd = new FileDescriptor();
        int status = open0(fd, path, read, write, append, write && options.contains(CREATE),
                write && options.contains(CREATE_NEW), truncate);
        if (status == 1) throw new FileAlreadyExistsException(path);
        if (status == 2) throw new NoSuchFileException(path);
        return new FileChannelImpl(fd, read ? new FileInputStream(fd) : null,
                write ? new FileOutputStream(fd) : null, append);
    }

    private void checkOpen() throws IOException {
        if (!isOpen()) throw new ClosedChannelException();
    }

    protected void implCloseChannel() throws IOException {
        // 关闭任一流会通过 FileDescriptor.closeAll 关闭其余共享流。
        if (input != null) input.close();
        else output.close();
    }

    public synchronized int read(ByteBuffer dst) throws IOException {
        checkOpen();
        if (input == null) throw new NonReadableChannelException();
        if (dst.isReadOnly()) throw new IllegalArgumentException();
        if (!dst.hasRemaining()) return 0;
        byte[] bytes = new byte[Math.min(dst.remaining(), 8192)];
        int count = input.read(bytes);
        if (count > 0) dst.put(bytes, 0, count);
        return count;
    }

    public synchronized int write(ByteBuffer src) throws IOException {
        checkOpen();
        if (output == null) throw new NonWritableChannelException();
        int count = src.remaining();
        byte[] bytes = new byte[Math.min(count, 8192)];
        while (src.hasRemaining()) {
            int n = Math.min(bytes.length, src.remaining());
            src.duplicate().get(bytes, 0, n);
            output.write(bytes, 0, n);
            src.position(src.position() + n);
        }
        return count;
    }

    public synchronized long position() throws IOException {
        checkOpen();
        return append ? size0() : position0();
    }

    public synchronized FileChannel position(long offset) throws IOException {
        if (offset < 0) throw new IllegalArgumentException();
        checkOpen();
        seek0(offset);
        return this;
    }

    public long size() throws IOException { checkOpen(); return size0(); }
    public void force(boolean metadata) throws IOException { checkOpen(); fd.sync(); }

    public synchronized FileChannel truncate(long length) throws IOException {
        if (length < 0) throw new IllegalArgumentException();
        checkOpen();
        if (output == null) throw new NonWritableChannelException();
        if (length < size0()) truncate0(length);
        if (position0() > length) seek0(length);
        return this;
    }

    public synchronized int read(ByteBuffer dst, long offset) throws IOException {
        long old = position();
        position(offset);
        try { return read(dst); } finally { position(old); }
    }

    public synchronized int write(ByteBuffer src, long offset) throws IOException {
        long old = position();
        position(offset);
        try { return write(src); } finally { position(old); }
    }

    public long read(ByteBuffer[] buffers, int off, int len) { throw new UnsupportedOperationException(); }
    public long write(ByteBuffer[] buffers, int off, int len) { throw new UnsupportedOperationException(); }
    public long transferTo(long pos, long size, WritableByteChannel dst) { throw new UnsupportedOperationException(); }
    public long transferFrom(ReadableByteChannel src, long pos, long size) { throw new UnsupportedOperationException(); }
    public MappedByteBuffer map(MapMode mode, long pos, long size) { throw new UnsupportedOperationException(); }
    public FileLock lock(long pos, long size, boolean shared) { throw new UnsupportedOperationException(); }
    public FileLock tryLock(long pos, long size, boolean shared) { throw new UnsupportedOperationException(); }
}
