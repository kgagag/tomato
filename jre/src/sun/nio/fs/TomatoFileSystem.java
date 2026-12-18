package sun.nio.fs;

import java.io.File;
import java.nio.file.*;
import java.nio.file.attribute.UserPrincipalLookupService;
import java.nio.file.spi.FileSystemProvider;
import java.util.Collections;
import java.util.Set;

final class TomatoFileSystem extends FileSystem {
    private final FileSystemProvider provider;
    TomatoFileSystem(FileSystemProvider provider) { this.provider = provider; }
    public FileSystemProvider provider() { return provider; }
    public boolean isOpen() { return true; }
    public boolean isReadOnly() { return false; }
    public String getSeparator() { return File.separator; }
    public Iterable<Path> getRootDirectories() { return Collections.singleton(getPath(File.separator)); }
    public Set<String> supportedFileAttributeViews() { return Collections.singleton("basic"); }

    public Path getPath(String first, String... more) {
        String path = first;
        for (String component : more) {
            if (component == null) throw new NullPointerException();
            path = path.isEmpty() ? component : path + File.separator + component;
        }
        return new TomatoPath(path);
    }

    public void close() { throw new UnsupportedOperationException(); }
    public Iterable<FileStore> getFileStores() { throw new UnsupportedOperationException(); }
    public PathMatcher getPathMatcher(String pattern) { throw new UnsupportedOperationException(); }
    public UserPrincipalLookupService getUserPrincipalLookupService() { throw new UnsupportedOperationException(); }
    public WatchService newWatchService() { throw new UnsupportedOperationException(); }
}
