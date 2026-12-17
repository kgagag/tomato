package tomato.test;

import java.io.ByteArrayOutputStream;
import java.io.PrintStream;

public class Test39 {
    public int test() {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        PrintStream stream = new PrintStream(bytes);
        String text = "输出一段中文和ying wen";
        stream.print(text);
        return !stream.checkError() && text.equals(bytes.toString()) ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Result.check("Test39", new Test39().test());
    }
}
