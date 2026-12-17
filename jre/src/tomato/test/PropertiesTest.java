package tomato.test;

import java.io.StringReader;
import java.io.IOException;
import java.util.Properties;

public class PropertiesTest {
    public static int test() {
        Properties defaults = new Properties();
        defaults.setProperty("theme", "light");
        Properties props = new Properties(defaults);
        try {
            props.load(new StringReader("# config\nname=Tomato\\u4E2D\nport: 8080\nkey\\ one=a\\\n b\n"));
            return props.getProperty("name").equals("Tomato中") && props.getProperty("port").equals("8080")
                    && props.getProperty("key one").equals("ab") && props.getProperty("theme").equals("light")
                    && !props.containsKey("theme") ? Result.SUCCESS : Result.FAILED;
        } catch (IOException unexpected) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
