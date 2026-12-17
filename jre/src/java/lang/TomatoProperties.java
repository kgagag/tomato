package java.lang;

import java.util.Properties;

// 由 System.registerNatives 引导，使用 JDK 的 Properties 存储可修改的属性。
final class TomatoProperties {
    static final Properties defaults = new Properties();

    private static native String get(String key);

    static {
        for (String key : new String[]{"file.separator", "path.separator", "line.separator",
                "user.dir", "java.io.tmpdir"}) {
            defaults.setProperty(key, get(key));
        }
        defaults.setProperty("file.encoding", "UTF-8");
        defaults.setProperty("user.language", "en");
        defaults.setProperty("user.country", "US");
    }
}
