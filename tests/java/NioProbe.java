package tomato.test;

import java.io.File;
import java.io.FileInputStream;
import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.file.*;
import java.nio.file.attribute.FileTime;
import java.util.Arrays;

public class NioProbe {
    private static void check(String key, boolean result) {
        if (!result) throw new AssertionError(key);
        System.out.println("@@nio/" + key + "=true");
    }

    // 同一对路径同时检查拼接、边界匹配和规范化。比较结果包含实际路径。
    private static void paths() {
        String[] samples = {"", ".", "..", "a", "ab", "a/b", "a/b/c", "a//b/", "a/./b",
                "a/../b", "../a", "../..", "a b", "中文/文档", "🍅.xls", "/", "/a", "/a/b",
                "/a/../../b", "/中文/文档"};
        for (int i = 0; i < samples.length; i++) {
            Path a = Paths.get(samples[i]);
            for (int j = 0; j < samples.length; j++) {
                Path b = new File(samples[j]).toPath();
                Path c = a.resolve(b).normalize();
                System.out.println("@@path/" + i + "/" + j + "=" + c + "|" + c.getNameCount()
                        + "|" + c.getParent() + "|" + c.getFileName()
                        + "|" + a.startsWith(b) + "|" + a.endsWith(b));
            }
        }
    }

    public static void main(String[] args) throws Exception {
        paths();
        Path dir = Paths.get("nio-probe");
        Path src = dir.resolve("番茄.txt"), dst = dir.resolve("copy.txt");
        Files.createDirectory(dir);
        try {
            try (DirectoryStream<Path> empty = Files.newDirectoryStream(dir)) {
                check("empty-directory", !empty.iterator().hasNext());
            }
            check("directory-access", dir.toFile().canWrite() && Files.isWritable(dir));
            check("absent-access", !Files.isReadable(src) && !Files.isWritable(src));
            check("relativize", dir.relativize(src).equals(src.getFileName()));
            check("subpath", src.subpath(0, 1).equals(dir));
            check("file", src.toFile().toPath().equals(src));
            Files.write(src, new byte[]{1, 2, 3});
            try (DirectoryStream<Path> stream = Files.newDirectoryStream(dir)) {
                java.util.Iterator<Path> entries = stream.iterator();
                check("directory-entry", entries.next().equals(src) && !entries.hasNext());
            }
            try (DirectoryStream<Path> stream = Files.newDirectoryStream(src)) {
                throw new AssertionError("opened file as directory");
            } catch (NotDirectoryException expected) {
                check("not-directory", true);
            }
            Files.write(src, new byte[]{4, 5}, StandardOpenOption.APPEND);
            check("append", Arrays.equals(Files.readAllBytes(src), new byte[]{1, 2, 3, 4, 5}));
            try (FileInputStream in = new FileInputStream(src.toFile())) {
                FileChannel ch = in.getChannel();
                check("shared", in.read() == 1 && ch.position() == 1 && ch.size() == 5);
                ByteBuffer b = ByteBuffer.allocate(2);
                check("positioned", ch.read(b, 2) == 2 && b.get(0) == 3 && in.read() == 2);
                check("eof", ch.position(5).read(ByteBuffer.allocate(1)) == -1);
            }
            try (FileChannel ch = FileChannel.open(src, StandardOpenOption.READ, StandardOpenOption.WRITE)) {
                ByteBuffer head = ByteBuffer.wrap(new byte[]{0, 1, 2}, 1, 2);
                ByteBuffer tail = ByteBuffer.allocateDirect(4);
                tail.putInt(0x03040506).flip();
                check("gather", ch.write(new ByteBuffer[]{head, tail}) == 6 && ch.position() == 6
                        && !head.hasRemaining() && !tail.hasRemaining());
                ch.position(0);
                tail.clear();
                ByteBuffer rest = ByteBuffer.allocate(4);
                rest.put(2, (byte) 99);
                ByteBuffer[] dest = {tail, rest};
                check("scatter", ch.read(dest) == 6 && tail.position() == 4 && rest.position() == 2);
                check("scatter-data", tail.getInt(0) == 0x01020304 && rest.getShort(0) == 0x0506
                        && rest.get(2) == 99);
                check("scatter-eof", ch.read(dest) == -1 && rest.position() == 2);
                ch.position(4);
                ch.truncate(2);
                check("truncate", ch.size() == 2 && ch.position() == 2);
            }
            Files.setLastModifiedTime(src, FileTime.fromMillis(1700000000000L));
            Files.copy(src, dst, StandardCopyOption.COPY_ATTRIBUTES);
            check("copy", Files.size(dst) == 2 && Files.getLastModifiedTime(dst).equals(Files.getLastModifiedTime(src)));
            try {
                Files.copy(src, dst);
                throw new AssertionError("overwrite");
            } catch (FileAlreadyExistsException expected) {
                check("exclusive", Files.size(dst) == 2);
            }
            Files.copy(src, src, StandardCopyOption.REPLACE_EXISTING);
            check("same", Files.isSameFile(src, dir.resolve("./番茄.txt")) && Files.size(src) == 2);
            Files.write(dst, new byte[]{0});
            Files.copy(src, dst, StandardCopyOption.REPLACE_EXISTING);
            check("overwrite", Arrays.equals(Files.readAllBytes(dst), new byte[]{1, 2}));
        } finally {
            Files.deleteIfExists(dst);
            Files.deleteIfExists(src);
            Files.delete(dir);
        }
    }
}
