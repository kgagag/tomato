package tomato.test;

public class SystemPropertiesTest {
    public static int test() {
        String key = "tomato.test.temp";
        String original = System.setProperty(key, "value");
        try {
            return "value".equals(System.getProperty(key))
                    && System.getProperty("line.separator").equals(System.lineSeparator())
                    && System.getProperty("file.separator").length() == 1
                    && Runtime.getRuntime().availableProcessors() >= 1
                    ? Result.SUCCESS : Result.FAILED;
        } finally {
            if (original == null) System.clearProperty(key);
            else System.setProperty(key, original);
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
