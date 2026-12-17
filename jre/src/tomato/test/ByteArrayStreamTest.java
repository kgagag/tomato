package tomato.test;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;

public class ByteArrayStreamTest {
    public static int test() {
        ByteArrayOutputStream out = new ByteArrayOutputStream(1);
        out.write(255);
        out.write(new byte[]{10, 20, 30}, 1, 2);
        ByteArrayInputStream in = new ByteArrayInputStream(out.toByteArray());
        out.reset();
        if (in.read() != 255 || in.available() != 2) return Result.FAILED;
        in.mark(2);
        in.skip(1);
        if (in.read() != 30) return Result.FAILED;
        in.reset();
        return in.read() == 20 && in.read() == 30 && in.read() == -1 && out.size() == 0
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
