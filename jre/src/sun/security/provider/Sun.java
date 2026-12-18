package sun.security.provider;

import java.security.Provider;

// rt.jar 中保留了 Java 8 的算法注册表和实现，但缺少 Security 默认加载的入口。
public final class Sun extends Provider {
    public Sun() {
        super("SUN", 1.8, "Java 8 security provider");
        SunEntries.putEntries(this);
    }
}
