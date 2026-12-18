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

    public static int testRuntime() {
        return !System.getProperty("java.vm.name").isEmpty()
                && !System.getProperty("java.specification.version").isEmpty()
                && !System.getProperty("java.version").isEmpty() ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Result.check("SystemPropertiesTest", test());
        Result.check("SystemPropertiesTest", testRuntime(), "testRuntime");
    }
}
