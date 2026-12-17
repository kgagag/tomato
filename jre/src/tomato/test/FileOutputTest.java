package tomato.test;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;

public class FileOutputTest {
    public static int test() throws IOException {
        File f = FileTest.create();
        try {
            try (FileOutputStream out = new FileOutputStream(f)) {
                out.write(new byte[]{0, 1, 2, 3}, 1, 2);
                out.write(0x1ff);
                out.getFD().sync();
            }
            try (FileOutputStream out = new FileOutputStream(f, true)) {
                out.write(4);
            }
            if (f.length() != 4) return Result.FAILED;
            try (FileInputStream in = new FileInputStream(f)) {
                if (in.read() != 1 || in.read() != 2 || in.read() != 255 || in.read() != 4) {
                    return Result.FAILED;
                }
            }
            try (FileOutputStream out = new FileOutputStream(f)) {
                out.write(9);
            }
            return f.length() == 1 ? Result.SUCCESS : Result.FAILED;
        } finally {
            FileTest.remove(f);
        }
    }

    public static void main(String[] args) throws IOException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
