package tomato.test;

import java.io.ByteArrayInputStream;
import java.io.InputStreamReader;
import java.io.IOException;

public class Utf8ReaderTest {
    public static int test() {
        try {
            byte[] data = "a中🍅".getBytes("UTF-8");
            ByteArrayInputStream source = new ByteArrayInputStream(data) {
                public int read(byte[] bytes, int off, int len) {
                    return super.read(bytes, off, Math.min(len, 1));
                }
            };
            try (InputStreamReader in = new InputStreamReader(source, "UTF-8")) {
                char[] out = new char[4];
                for (int i = 0; i < out.length; i++) out[i] = (char) in.read();
                return new String(out).equals("a中🍅") && in.read() == -1
                        ? Result.SUCCESS : Result.FAILED;
            }
        } catch (IOException unexpected) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
