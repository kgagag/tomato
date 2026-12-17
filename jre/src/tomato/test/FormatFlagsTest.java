package tomato.test;

import java.util.Locale;

public class FormatFlagsTest {
    public static int test() {
        String hex = String.format(Locale.US, "%1$#06x %1$o %<d %%", 31);
        String text = String.format(Locale.US, "[%-5.3s] %b %c", "tomato", null, 65);
        return hex.equals("0x001f 37 31 %") && text.equals("[tom  ] false A")
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
