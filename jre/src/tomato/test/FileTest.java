package tomato.test;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;

public class FileTest {
    static File create() throws IOException {
        File f = new File(System.getProperty("java.io.tmpdir"), "tomato-" + System.nanoTime() + "-测试.tmp");
        if (!f.createNewFile()) throw new IOException("File already exists");
        return f;
    }

    static void remove(File f) throws IOException {
        if (!f.delete() || f.exists()) throw new IOException("Failed to remove temporary file");
    }

    public static int test() throws IOException {
        File f = create();
        try {
            return f.exists() && f.isFile() && !f.isDirectory() && f.length() == 0
                    && f.getParentFile().isDirectory() && !f.createNewFile()
                    && f.getName().startsWith("tomato-") ? Result.SUCCESS : Result.FAILED;
        } finally {
            remove(f);
        }
    }

    public static int testDirectoryAccess() throws IOException {
        File file = create();
        try {
            File dir = file.getParentFile();
            return dir.canWrite() && file.canRead() && file.canWrite()
                    ? Result.SUCCESS : Result.FAILED;
        } finally {
            remove(file);
        }
    }

    public static int testRename() throws IOException {
        File source = create();
        File archive = new File(source.getPath() + ".bak");
        try {
            try (FileOutputStream out = new FileOutputStream(source)) {
                out.write(42);
            }
            if (!source.renameTo(archive) || source.exists() || !archive.isFile()) return Result.FAILED;
            try (FileInputStream in = new FileInputStream(archive)) {
                return in.read() == 42 && in.read() == -1 ? Result.SUCCESS : Result.FAILED;
            }
        } finally {
            remove(source.exists() ? source : archive);
        }
    }

    public static int testRenameFailure() throws IOException {
        File file = create();
        try {
            File missing = new File(file.getPath() + ".missing");
            return !missing.renameTo(file) && !file.renameTo(new File(file, "child")) && file.isFile()
                    ? Result.SUCCESS : Result.FAILED;
        } finally {
            remove(file);
        }
    }

    public static void main(String[] args) throws IOException {
        Result.check("FileTest", testRename(), "testRename");
        Result.check("FileTest", testRenameFailure(), "testRenameFailure");
        Result.check("FileTest", testDirectoryAccess(), "testDirectoryAccess");
        Result.check("FileTest", test());
    }
}
