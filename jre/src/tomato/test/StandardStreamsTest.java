package tomato.test;

import java.io.FileDescriptor;
import java.io.PrintStream;
import java.io.InputStream;
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;

public class StandardStreamsTest {
    public static int test() {
        PrintStream out = System.out;
        PrintStream err = System.err;
        InputStream in = System.in;
        if (out == null || err == null || in == null || out == err
                || !FileDescriptor.in.valid() || !FileDescriptor.out.valid() || !FileDescriptor.err.valid()) {
            return Result.FAILED;
        }
        ByteArrayOutputStream first = new ByteArrayOutputStream();
        ByteArrayOutputStream second = new ByteArrayOutputStream();
        try {
            System.setOut(new PrintStream(first));
            System.setErr(new PrintStream(second));
            System.setIn(new ByteArrayInputStream(new byte[]{42}));
            System.out.println(System.in.read());
            System.err.print("错误🍅");
            return first.toString().equals("42" + System.lineSeparator())
                    && second.toString().equals("错误🍅") && System.in.read() == -1
                    ? Result.SUCCESS : Result.FAILED;
        } catch (java.io.IOException unexpected) {
            return Result.FAILED;
        } finally {
            System.setOut(out);
            System.setErr(err);
            System.setIn(in);
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
