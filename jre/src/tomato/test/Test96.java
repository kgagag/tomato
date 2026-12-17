package tomato.test;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;

public class Test96 {
    public int test() throws IOException {
        File file = FileTest.create();
        byte[] bytes = "哈哈哈".getBytes();
        try (FileOutputStream out = new FileOutputStream(file)) {
            out.write(bytes, 0, bytes.length);
            return file.length() == bytes.length ? Result.SUCCESS : Result.FAILED;
        } finally {
            FileTest.remove(file);
        }
    }

    public static void main(String[] args) throws IOException {
        Test96 test96 = new Test96();
        Result.check("Test96", test96.test());
    }
}
