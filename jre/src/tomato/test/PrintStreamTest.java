package tomato.test;

import java.io.PrintStream;
import java.io.ByteArrayOutputStream;
import java.util.HashMap;

public class PrintStreamTest {
    public static int test() {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        PrintStream p = new PrintStream(bytes, true);
        HashMap<String, Integer> map = new HashMap<>();
        map.put("Tomato", 666);
        p.println(map);
        p.printf("%s:%04d", "中", 7);
        p.append(' ').append("abc", 1, 3);
        p.print((Object) null);
        p.print(true);
        p.print(-1.5);
        if (p.checkError() || !bytes.toString().equals("{Tomato=666}" + System.lineSeparator()
                + "中:0007 bcnulltrue-1.5")) return Result.FAILED;
        p.close();
        p.print("closed");
        return p.checkError() ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
