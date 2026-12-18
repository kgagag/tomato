package sun.nio.fs;

import java.io.File;
import java.io.IOException;
import java.net.URI;
import java.net.URISyntaxException;
import java.nio.file.*;
import java.util.ArrayList;
import java.util.List;

// AbstractPath 已提供字符串重载、迭代器和 toFile。路径计算不访问磁盘。
final class TomatoPath extends AbstractPath {
    private final File file;
    private final String root;
    private final List<String> names = new ArrayList<>();

    TomatoPath(String path) {
        if (path.indexOf(0) >= 0) throw new InvalidPathException(path, "NUL");
        file = new File(path);
        String value = file.getPath();
        int start = !file.isAbsolute() ? 0 : value.startsWith(File.separator) ? 1 : 3;
        root = value.substring(0, start);
        while (start < value.length()) {
            int end = value.indexOf(File.separatorChar, start);
            if (end < 0) end = value.length();
            names.add(value.substring(start, end));
            start = end + 1;
        }
        if (value.isEmpty()) names.add("");
    }

    public FileSystem getFileSystem() { return FileSystems.getDefault(); }
    public boolean isAbsolute() { return file.isAbsolute(); }
    public Path getRoot() { return isAbsolute() ? new TomatoPath(root) : null; }
    public Path getParent() { return file.getParent() == null ? null : new TomatoPath(file.getParent()); }
    public Path getFileName() { return names.isEmpty() ? null : new TomatoPath(file.getName()); }
    public int getNameCount() { return names.size(); }
    public Path getName(int i) { return subpath(i, i + 1); }

    public Path subpath(int start, int end) {
        if (start < 0 || end > names.size() || start >= end) throw new IllegalArgumentException();
        return new TomatoPath(String.join(File.separator, names.subList(start, end)));
    }

    public boolean startsWith(Path other) {
        if (!(other instanceof TomatoPath)) return false;
        TomatoPath p = (TomatoPath) other;
        return root.equals(p.root) && names.size() >= p.names.size()
                && names.subList(0, p.names.size()).equals(p.names);
    }

    public boolean endsWith(Path other) {
        if (!(other instanceof TomatoPath)) return false;
        if (other.isAbsolute()) return equals(other);
        int start = names.size() - other.getNameCount();
        return start >= 0 && names.subList(start, names.size()).equals(((TomatoPath) other).names);
    }

    public Path resolve(Path other) {
        if (!(other instanceof TomatoPath)) throw new ProviderMismatchException();
        if (other.isAbsolute() || toString().isEmpty()) return other;
        return new TomatoPath(new File(file, other.toString()).getPath());
    }

    public Path normalize() {
        List<String> parts = new ArrayList<>();
        for (String part : names) {
            if (".".equals(part)) continue;
            if ("..".equals(part)) {
                int last = parts.size() - 1;
                if (last >= 0 && !"..".equals(parts.get(last))) {
                    parts.remove(last);
                    continue;
                }
                if (isAbsolute()) continue;
            }
            parts.add(part);
        }
        return new TomatoPath(root + String.join(File.separator, parts));
    }

    public Path relativize(Path other) {
        if (!(other instanceof TomatoPath)) throw new ProviderMismatchException();
        TomatoPath p = (TomatoPath) other;
        if (!root.equals(p.root)) throw new IllegalArgumentException();
        if (toString().isEmpty()) return other;
        int i = 0;
        while (i < names.size() && i < p.names.size() && names.get(i).equals(p.names.get(i))) i++;
        List<String> parts = new ArrayList<>();
        for (int j = i; j < names.size(); j++) parts.add("..");
        parts.addAll(p.names.subList(i, p.names.size()));
        return new TomatoPath(String.join(File.separator, parts));
    }

    public Path toAbsolutePath() { return isAbsolute() ? this : new TomatoPath(file.getAbsolutePath()); }
    public Path toRealPath(LinkOption... options) throws IOException {
        if (options.length != 0) throw new UnsupportedOperationException();
        if (!file.exists()) throw new NoSuchFileException(toString());
        return new TomatoPath(file.getCanonicalPath());
    }
    public URI toUri() {
        String path = file.getAbsolutePath().replace(File.separatorChar, '/');
        if (!path.startsWith("/")) path = "/" + path;
        if (file.isDirectory() && !path.endsWith("/")) path += "/";
        try { return new URI("file", "", path, null); }
        catch (URISyntaxException e) { throw new IllegalArgumentException(e); }
    }

    public WatchKey register(WatchService watcher, WatchEvent.Kind<?>[] events, WatchEvent.Modifier... modifiers) {
        throw new UnsupportedOperationException();
    }
    public String toString() { return file.getPath(); }
    public int compareTo(Path p) { return file.compareTo(((TomatoPath) p).file); }
    public boolean equals(Object p) { return p instanceof TomatoPath && file.equals(((TomatoPath) p).file); }
    public int hashCode() { return file.hashCode(); }
}
