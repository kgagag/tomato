package tomato.test;

import java.io.BufferedReader;
import java.io.StringReader;
import java.io.IOException;

public class BufferedReaderTest {
    public static int test() throws IOException {
        try (BufferedReader reader = new BufferedReader(new StringReader("a\r\n中\n\nlast"), 2)) {
            if (!reader.readLine().equals("a")) return Result.FAILED;
            reader.mark(8);
            if (!reader.readLine().equals("中") || !reader.readLine().equals("")) return Result.FAILED;
            reader.reset();
            return reader.readLine().equals("中") && reader.readLine().isEmpty()
                    && reader.readLine().equals("last") && reader.readLine() == null
                    ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static void main(String[] args) throws IOException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
