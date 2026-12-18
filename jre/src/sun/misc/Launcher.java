package sun.misc;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.net.URLConnection;
import java.net.URLStreamHandler;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Enumeration;

// 运行库在前，命令行指定的应用 JAR 在后。
public final class Launcher {
    private static final Launcher instance = new Launcher();
    private final ClassLoader loader = new RuntimeLoader();

    public static Launcher getLauncher() { return instance; }
    public ClassLoader getClassLoader() { return loader; }

    private static final int SOURCE_COUNT = 3;
    private static native byte[] readResource(String name, int source);

    private static final class RuntimeLoader extends ClassLoader {
        RuntimeLoader() { super(null); }

        protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
            return Class.forName(name, false, this);
        }

        public URL getResource(String name) {
            for (int i = 0; i < SOURCE_COUNT; i++) {
                URL url = resource(name, i);
                if (url != null) return url;
            }
            return null;
        }

        public Enumeration<URL> getResources(String name) {
            ArrayList<URL> urls = new ArrayList<>();
            for (int i = 0; i < SOURCE_COUNT; i++) {
                URL url = resource(name, i);
                if (url != null) urls.add(url);
            }
            return Collections.enumeration(urls);
        }
    }

    private static URL resource(String name, int source) {
        byte[] bytes = readResource(name, source);
        if (bytes == null) return null;
        String base = source == 0 ? "tomato:/rt-mod.jar/" : source == 1 ? "tomato:/rt.jar/" : "tomato:/application.jar/";
        try {
            return new URL(null, base + name, new URLStreamHandler() {
                protected URLConnection openConnection(URL url) {
                    return new URLConnection(url) {
                        public void connect() { connected = true; }
                        public int getContentLength() { return bytes.length; }
                        public InputStream getInputStream() {
                            connect();
                            return new ByteArrayInputStream(bytes);
                        }
                    };
                }
            });
        } catch (IOException e) {
            throw new IllegalArgumentException(name, e);
        }
    }
}
