package tomato.test;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;

public class FileBoundsTest {
    public static int test() throws IOException {
        File f = FileTest.create();
        try (FileOutputStream out = new FileOutputStream(f); FileInputStream in = new FileInputStream(f)) {
            byte[] b = new byte[2];
            try {
                out.write(b, 1, Integer.MAX_VALUE);
                return Result.FAILED;
            } catch (IndexOutOfBoundsException expected) {
                if (f.length() != 0) return Result.FAILED;
            }
            try {
                in.read(b, -1, 1);
                return Result.FAILED;
            } catch (IndexOutOfBoundsException expected) {
                try {
                    in.read(null, 0, 0);
                    return Result.FAILED;
                } catch (NullPointerException missing) {
                    return Result.SUCCESS;
                }
            }
        } finally {
            FileTest.remove(f);
        }
    }

    public static void main(String[] args) throws IOException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
