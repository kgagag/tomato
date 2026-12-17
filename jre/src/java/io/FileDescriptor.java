package java.io;

import java.util.ArrayList;

// 文件由 Native 层按此对象的 ID 持有，不向 Java 暴露宿主机的句柄。
public final class FileDescriptor {
    public static final FileDescriptor in = new FileDescriptor();
    public static final FileDescriptor out = new FileDescriptor();
    public static final FileDescriptor err = new FileDescriptor();

    private final ArrayList<Closeable> streams = new ArrayList<>();
    private boolean closed;

    public native boolean valid();

    public void sync() throws SyncFailedException {
        if (!sync0()) throw new SyncFailedException("Cannot sync file");
    }

    private native boolean sync0();

    void attach(Closeable stream) {
        streams.add(stream);
    }

    void closeAll(Closeable releaser) throws IOException {
        if (closed) return;
        closed = true;
        try {
            for (Closeable stream : streams) stream.close();
        } finally {
            streams.clear();
            releaser.close();
        }
    }
}
