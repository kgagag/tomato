package tomato.test;

import java.io.BufferedInputStream;
import java.io.ByteArrayInputStream;
import java.io.IOException;

public class BufferedInputTest {
    public static int test() throws IOException {
        byte[] data = {0, 1, 2, 3, 4, 5, 6};
        BufferedInputStream in = new BufferedInputStream(new ByteArrayInputStream(data), 3);
        if (in.read() != 0 || !in.markSupported()) return Result.FAILED;
        in.mark(4);
        byte[] dst = new byte[6];
        if (in.read(dst, 1, 4) != 4 || dst[1] != 1 || dst[4] != 4) return Result.FAILED;
        in.reset();
        if (in.skip(2) != 2 || in.read() != 3 || in.available() != 3) return Result.FAILED;
        in.close();
        try {
            in.read();
            return Result.FAILED;
        } catch (IOException expected) {
            return Result.SUCCESS;
        }
    }

    public static void main(String[] args) throws IOException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
