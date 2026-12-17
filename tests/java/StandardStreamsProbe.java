package tomato.test;

import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.util.HashMap;

public class StandardStreamsProbe {
    // Returning an integer, even a test status, must not print anything.
    private static int identity(int value) { return value; }

    public static void main(String[] args) throws Exception {
        if (identity(Result.SUCCESS) != Result.SUCCESS || identity(Result.FAILED) != Result.FAILED)
            throw new AssertionError();
        BufferedReader reader = new BufferedReader(new InputStreamReader(System.in, "UTF-8"));
        HashMap<String, Integer> map = new HashMap<>();
        map.put("Tomato", 666);
        System.out.print("@@out/");
        System.out.println(reader.readLine());
        System.out.println("@@map/" + map);
        System.err.println("@@err/中文🍅");
        System.out.printf("@@number/%04d%n", 42);
    }
}
