package sun.nio.fs;

import java.io.IOException;
import java.nio.file.NoSuchFileException;
import java.nio.file.attribute.BasicFileAttributes;
import java.nio.file.attribute.FileTime;

final class TomatoAttributes implements BasicFileAttributes {
    // 一次 stat 取得同一时刻的类型、大小和时间戳。
    private static native long[] stat(String path, boolean follow) throws IOException;
    private static native void setTimes0(String path, long modified, long accessed) throws IOException;
    private final long[] values;

    TomatoAttributes(long[] values) { this.values = values; }
    public boolean isRegularFile() { return values[0] == 1; }
    public boolean isDirectory() { return values[0] == 2; }
    public boolean isSymbolicLink() { return values[0] == 3; }
    public boolean isOther() { return values[0] == 0; }
    public long size() { return values[1]; }
    public FileTime lastModifiedTime() { return FileTime.fromMillis(values[2]); }
    public FileTime lastAccessTime() { return FileTime.fromMillis(values[3]); }
    public FileTime creationTime() { return FileTime.fromMillis(values[4]); }
    public Object fileKey() { return null; }

    static final class View extends AbstractBasicFileAttributeView {
        private final String path;
        private final boolean follow;
        View(String path, boolean follow) { this.path = path; this.follow = follow; }
        public BasicFileAttributes readAttributes() throws IOException {
            long[] data = stat(path, follow);
            if (data == null) throw new NoSuchFileException(path);
            return new TomatoAttributes(data);
        }
        public void setTimes(FileTime modified, FileTime accessed, FileTime created) throws IOException {
            if (!follow && readAttributes().isSymbolicLink()) throw new UnsupportedOperationException();
            // 宿主文件系统通常不允许修改创建时间。
            setTimes0(path, modified == null ? Long.MIN_VALUE : modified.toMillis(),
                    accessed == null ? Long.MIN_VALUE : accessed.toMillis());
        }
    }
}
