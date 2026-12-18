package sun.nio.fs;

import java.io.*;
import java.net.URI;
import java.nio.channels.FileChannel;
import java.nio.file.*;
import java.nio.file.attribute.*;
import java.nio.file.spi.FileSystemProvider;
import java.util.Map;
import java.util.Set;
import sun.nio.ch.FileChannelImpl;

// 保留 JDK 的 Files、Paths 和 FileSystems，只替换依赖 Windows 本地库的默认提供者。
public final class DefaultFileSystemProvider extends AbstractFileSystemProvider {
    private final FileSystem fs = new TomatoFileSystem(this);
    public static FileSystemProvider create() { return new DefaultFileSystemProvider(); }
    public String getScheme() { return "file"; }
    public FileSystem getFileSystem(URI uri) {
        if (!"file".equalsIgnoreCase(uri.getScheme())) throw new IllegalArgumentException();
        return fs;
    }
    public FileSystem newFileSystem(URI uri, Map<String, ?> env) { throw new FileSystemAlreadyExistsException(); }
    public Path getPath(URI uri) {
        if (uri.getAuthority() != null || uri.getQuery() != null || uri.getFragment() != null)
            throw new IllegalArgumentException();
        return getFileSystem(uri).getPath(uri.getPath());
    }

    private static String name(Path path) {
        if (path == null) throw new NullPointerException();
        if (!(path instanceof TomatoPath)) throw new ProviderMismatchException();
        return path.toString().isEmpty() ? "." : path.toString();
    }

    public FileChannel newFileChannel(Path path, Set<? extends OpenOption> options,
                                      FileAttribute<?>... attrs) throws IOException {
        if (attrs.length != 0) throw new UnsupportedOperationException();
        return FileChannelImpl.openFile(name(path), options);
    }

    public FileChannel newByteChannel(Path path, Set<? extends OpenOption> options,
                                      FileAttribute<?>... attrs) throws IOException {
        return newFileChannel(path, options, attrs);
    }

    public void checkAccess(Path path, AccessMode... modes) throws IOException {
        File file = new File(name(path));
        if (!file.exists()) throw new NoSuchFileException(path.toString());
        for (AccessMode mode : modes) {
            if (mode == null) throw new NullPointerException();
            if (!access0(file.getPath(), mode.name())) throw new AccessDeniedException(path.toString());
        }
    }
    private static native boolean access0(String path, String mode);

    public void createDirectory(Path dir, FileAttribute<?>... attrs) throws IOException {
        if (attrs.length != 0) throw new UnsupportedOperationException();
        File f = new File(name(dir));
        if (f.mkdir()) return;
        if (f.exists()) throw new FileAlreadyExistsException(f.getPath());
        if (f.getParentFile() != null && !f.getParentFile().exists()) throw new NoSuchFileException(f.getParent());
        throw new IOException("Cannot create " + f);
    }

    boolean implDelete(Path path, boolean failIfMissing) throws IOException {
        File file = new File(name(path));
        if (file.delete()) return true;
        if (file.exists()) throw new IOException("Cannot delete " + path);
        if (failIfMissing) throw new NoSuchFileException(path.toString());
        return false;
    }

    public boolean isSameFile(Path a, Path b) throws IOException {
        if (a.equals(b)) return true;
        checkAccess(a);
        checkAccess(b);
        return sameFile0(name(a), name(b));
    }
    private static native boolean sameFile0(String a, String b) throws IOException;
    public boolean isHidden(Path p) { return new File(name(p)).isHidden(); }

    public void copy(Path source, Path target, CopyOption... options) throws IOException {
        boolean replace = false, attributes = false;
        for (CopyOption opt : options) {
            if (opt == StandardCopyOption.REPLACE_EXISTING) replace = true;
            else if (opt == StandardCopyOption.COPY_ATTRIBUTES) attributes = true;
            else if (opt == null) throw new NullPointerException();
            else throw new UnsupportedOperationException(opt.toString());
        }
        BasicFileAttributes src = readAttributes(source, BasicFileAttributes.class);
        if (Files.exists(target) && isSameFile(source, target)) return;
        if (!src.isRegularFile()) throw new UnsupportedOperationException("Regular files only");
        try (InputStream in = newInputStream(source)) {
            // 先打开源文件。CREATE_NEW 避免覆盖并发创建的文件或跟随目标符号链接。
            if (replace) deleteIfExists(target);
            try (OutputStream out = newOutputStream(target, StandardOpenOption.CREATE_NEW)) {
                byte[] bytes = new byte[8192];
                int n;
                while ((n = in.read(bytes)) != -1) out.write(bytes, 0, n);
            }
        }
        if (attributes) {
            getFileAttributeView(target, BasicFileAttributeView.class)
                    .setTimes(src.lastModifiedTime(), src.lastAccessTime(), src.creationTime());
        }
    }

    private static TomatoAttributes.View view(Path p, LinkOption... options) {
        boolean follow = true;
        for (LinkOption option : options) {
            if (option == null) throw new NullPointerException();
            if (option == LinkOption.NOFOLLOW_LINKS) follow = false;
        }
        return new TomatoAttributes.View(name(p), follow);
    }

    DynamicFileAttributeView getFileAttributeView(Path p, String type, LinkOption... options) {
        return "basic".equals(type) ? view(p, options) : null;
    }

    public <V extends FileAttributeView> V getFileAttributeView(Path p, Class<V> type, LinkOption... options) {
        return type == BasicFileAttributeView.class ? type.cast(view(p, options)) : null;
    }

    public <A extends BasicFileAttributes> A readAttributes(Path p, Class<A> type, LinkOption... options)
            throws IOException {
        if (type != BasicFileAttributes.class) throw new UnsupportedOperationException();
        return type.cast(view(p, options).readAttributes());
    }

    public FileStore getFileStore(Path path) { throw new UnsupportedOperationException(); }
    public DirectoryStream<Path> newDirectoryStream(Path dir, DirectoryStream.Filter<? super Path> filter) {
        throw new UnsupportedOperationException();
    }
    public void move(Path src, Path dst, CopyOption... options) { throw new UnsupportedOperationException(); }
}
