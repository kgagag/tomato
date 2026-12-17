package tomato.test;

import java.io.ByteArrayOutputStream;
import java.io.OutputStreamWriter;
import java.io.IOException;

public class OutputStreamWriterTest {
    public static int test() {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        try {
            OutputStreamWriter writer = new OutputStreamWriter(out, "UTF-8");
            writer.write('A');
            writer.write(0xD83C);
            writer.flush();
            if (!out.toString().equals("A")) return Result.FAILED;
            writer.write(0xDF45);
            writer.write("abc", 1, 2);
            writer.write(0xD800);
            writer.close();
            return out.toString().equals("A🍅bc?") ? Result.SUCCESS : Result.FAILED;
        } catch (IOException unexpected) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
