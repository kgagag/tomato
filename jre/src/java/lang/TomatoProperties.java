package java.lang;

import java.util.Properties;

// 由 System.registerNatives 引导，使用 JDK 的 Properties 存储可修改的属性。
final class TomatoProperties {
    static final Properties defaults = new Properties();
    static final Properties saved = new Properties();

    private static native String get(String key);

    static {
        for (String key : new String[]{"file.separator", "path.separator", "line.separator",
                "user.dir", "java.io.tmpdir", "java.home"}) {
            defaults.setProperty(key, get(key));
        }
        defaults.setProperty("java.vm.name", "Tomato");
        defaults.setProperty("java.specification.version", "1.8");
        defaults.setProperty("java.version", "1.8.0");
        defaults.setProperty("file.encoding", "UTF-8");
        defaults.setProperty("sun.jnu.encoding", "UTF-8");
        defaults.setProperty("user.language", "en");
        defaults.setProperty("user.country", "US");
        // 共享不可变的字符串值，后续应用修改属性不会影响 VM 的启动快照。
        saved.putAll(defaults);
    }
}
