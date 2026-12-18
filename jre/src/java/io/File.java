package java.io;

// JDK 8 的 Windows 版 File 初始化依赖 Unsafe。这里仅提供普通文件和目录的常用接口。
public class File implements Comparable<File>, Serializable {
    public static final String separator = System.getProperty("file.separator");
    public static final char separatorChar = separator.charAt(0);
    public static final String pathSeparator = System.getProperty("path.separator");
    public static final char pathSeparatorChar = pathSeparator.charAt(0);

    private final String path;

    public File(String name) {
        if (name == null) throw new NullPointerException();
        if (separatorChar == '\\') name = name.replace('/', '\\');
        String twice = separator + separator;
        while (name.contains(twice)) name = name.replace(twice, separator);
        if (name.endsWith(separator) && name.length() > rootLength(name)) {
            name = name.substring(0, name.length() - 1);
        }
        path = name;
    }

    public File(java.net.URI uri) {
        this(java.nio.file.Paths.get(uri).toString());
    }

    public java.net.URI toURI() { return toPath().toUri(); }

    private boolean accessible(java.nio.file.AccessMode mode) {
        if (isInvalid()) return false;
        try {
            java.nio.file.Path p = toPath();
            p.getFileSystem().provider().checkAccess(p, mode);
            return true;
        } catch (IOException e) {
            return false;
        }
    }

    public boolean canRead() { return accessible(java.nio.file.AccessMode.READ); }
    public boolean canWrite() { return accessible(java.nio.file.AccessMode.WRITE); }
    public boolean canExecute() { return accessible(java.nio.file.AccessMode.EXECUTE); }

    public File(String parent, String child) {
        this(join(parent, child));
    }

    public File(File parent, String child) {
        this(parent == null ? null : parent.getPath(), child);
    }

    private static String join(String parent, String child) {
        if (child == null) throw new NullPointerException();
        if (parent == null) return child;
        if (parent.isEmpty()) parent = separator;
        return child.isEmpty() ? parent : parent + separator + child;
    }

    private static int rootLength(String s) {
        if (separatorChar == '\\' && s.length() >= 3 && s.charAt(1) == ':' && s.charAt(2) == '\\') {
            return 3;
        }
        return s.startsWith(separator) ? 1 : 0;
    }

    final boolean isInvalid() { return path.indexOf('\0') >= 0; }
    public java.nio.file.Path toPath() { return java.nio.file.Paths.get(path); }
    public String getPath() { return path; }
    public String getName() { return path.substring(path.lastIndexOf(separatorChar) + 1); }

    public String getParent() {
        int end = path.lastIndexOf(separatorChar);
        if (end < 0 || path.length() == rootLength(path)) return null;
        return path.substring(0, Math.max(end, rootLength(path)));
    }

    public File getParentFile() {
        String parent = getParent();
        return parent == null ? null : new File(parent);
    }

    public boolean isAbsolute() { return rootLength(path) != 0; }
    private static native String canonicalize(String path) throws IOException;
    public String getCanonicalPath() throws IOException {
        if (isInvalid()) throw new IOException("Invalid file path");
        return canonicalize(getAbsolutePath());
    }
    public File getCanonicalFile() throws IOException { return new File(getCanonicalPath()); }
    public String getAbsolutePath() { return getAbsoluteFile().getPath(); }
    public File getAbsoluteFile() {
        return isAbsolute() ? this : new File(System.getProperty("user.dir"), path);
    }

    public String toString() { return path; }
    public int compareTo(File other) { return path.compareTo(other.path); }
    public int hashCode() { return path.hashCode() ^ 1234321; }
    public boolean equals(Object other) {
        return other instanceof File && path.equals(((File) other).path);
    }

    private static native int getBooleanAttributes(String path);
    private static native long getLength(String path);
    private static native boolean createFileExclusively(String path) throws IOException;
    private static native boolean delete0(String path);
    private static native boolean mkdir0(String path);

    public boolean exists() { return (getBooleanAttributes(path) & 1) != 0; }
    public boolean isFile() { return (getBooleanAttributes(path) & 2) != 0; }
    public boolean isDirectory() { return (getBooleanAttributes(path) & 4) != 0; }
    public boolean isHidden() { return (getBooleanAttributes(path) & 8) != 0; }
    public long lastModified() {
        try { return java.nio.file.Files.getLastModifiedTime(toPath()).toMillis(); }
        catch (IOException | java.nio.file.InvalidPathException e) { return 0; }
    }
    public boolean setLastModified(long time) {
        if (time < 0) throw new IllegalArgumentException();
        try {
            java.nio.file.Files.setLastModifiedTime(toPath(), java.nio.file.attribute.FileTime.fromMillis(time));
            return true;
        } catch (IOException | java.nio.file.InvalidPathException e) {
            return false;
        }
    }
    public long length() { return getLength(path); }
    public boolean delete() { return delete0(path); }
    public boolean mkdir() { return mkdir0(path); }
    public boolean createNewFile() throws IOException {
        if (isInvalid()) throw new IOException("Invalid file path");
        return createFileExclusively(path);
    }
}
