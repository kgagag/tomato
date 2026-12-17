package tomato.test;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.BufferedReader;

public class FileLinesTest {
    public static int test() {
        try {
            File f = FileTest.create();
            try {
                try (FileOutputStream out = new FileOutputStream(f)) {
                    out.write("tomato\r\n中文🍅\n".getBytes("UTF-8"));
                }
                try (BufferedReader in = new BufferedReader(new InputStreamReader(new FileInputStream(f), "UTF-8"))) {
                    return in.readLine().equals("tomato") && in.readLine().equals("中文🍅")
                            && in.readLine() == null ? Result.SUCCESS : Result.FAILED;
                }
            } finally {
                FileTest.remove(f);
            }
        } catch (IOException unexpected) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
