package tomato.test;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;

public class BufferedFileTest {
    public static int test() throws IOException {
        File f = FileTest.create();
        try {
            try (BufferedOutputStream out = new BufferedOutputStream(new FileOutputStream(f), 3)) {
                out.write(7);
                out.write(8);
                if (f.length() != 0) return Result.FAILED;
                out.flush();
                if (f.length() != 2) return Result.FAILED;
                out.write(9);
            }
            try (BufferedInputStream in = new BufferedInputStream(new FileInputStream(f), 2)) {
                in.mark(3);
                if (in.read() != 7 || in.read() != 8 || in.read() != 9) return Result.FAILED;
                in.reset();
                return in.read() == 7 ? Result.SUCCESS : Result.FAILED;
            }
        } finally {
            FileTest.remove(f);
        }
    }

    public static void main(String[] args) throws IOException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
