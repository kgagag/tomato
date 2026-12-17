package tomato.test;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;

public class FileInputTest {
    public static int test() throws IOException {
        File f = FileTest.create();
        try {
            try (FileOutputStream out = new FileOutputStream(f)) {
                out.write(new byte[]{1, 2, -1, 4, 5});
            }
            try (FileInputStream in = new FileInputStream(f)) {
                byte[] b = {8, 8, 8, 8};
                if (in.available() != 5 || in.skip(2) != 2 || in.read() != 255) return Result.FAILED;
                return in.read(b, 1, 3) == 2 && b[0] == 8 && b[1] == 4 && b[2] == 5 && b[3] == 8
                        && in.available() == 0 && in.read() == -1 && in.read(b) == -1
                        && in.read(b, 0, 0) == 0 ? Result.SUCCESS : Result.FAILED;
            }
        } finally {
            FileTest.remove(f);
        }
    }

    public static void main(String[] args) throws IOException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
