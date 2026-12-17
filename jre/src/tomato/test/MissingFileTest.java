package tomato.test;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileNotFoundException;
import java.io.IOException;

public class MissingFileTest {
    public static int test() throws IOException {
        File f = FileTest.create();
        FileTest.remove(f);
        try (FileInputStream in = new FileInputStream(f)) {
            return Result.FAILED;
        } catch (FileNotFoundException expected) {
            return !f.exists() ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static void main(String[] args) throws IOException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
