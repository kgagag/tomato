package tomato.test;

import java.io.File;
import java.io.IOException;

public class DirectoryTest {
    public static int test() throws IOException {
        File parent = new File(System.getProperty("java.io.tmpdir"), "tomato-dir-" + System.nanoTime());
        if (!parent.mkdir()) return Result.FAILED;
        try {
            File child = new File(parent, "child");
            if (!child.createNewFile()) return Result.FAILED;
            try {
                return parent.isDirectory() && !parent.isFile() && !parent.mkdir()
                        && !parent.delete() && child.getParentFile().equals(parent)
                        && child.getAbsoluteFile().equals(child) && child.isAbsolute()
                        ? Result.SUCCESS : Result.FAILED;
            } finally {
                FileTest.remove(child);
            }
        } finally {
            FileTest.remove(parent);
        }
    }

    public static void main(String[] args) throws IOException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
