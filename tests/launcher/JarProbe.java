package demo;

import java.io.InputStream;
import java.util.jar.JarFile;
import java.util.zip.ZipEntry;

// 单独打包，确保主类、内部类和资源都来自传入的应用 JAR。
public class JarProbe {
    static class Helper {
        static String name() { return Helper.class.getName(); }
    }
    public static void main(String[] args) throws Exception {
        // 即使工作目录里有测试包，-jar 也只应该看到应用和标准库。
        if (JarProbe.class.getClassLoader() == null || String.class.getClassLoader() != null)
            throw new AssertionError("Wrong class loader");
        try {
            Class.forName("tomato.test.Test");
            throw new AssertionError("Tests leaked into the application class path");
        } catch (ClassNotFoundException expected) {
        }
        try (JarFile file = new JarFile("app.jar")) {
            System.out.println("@@jar/manifest=" + file.getManifest().getMainAttributes().getValue("Main-Class"));
            System.out.println("@@jar/missing=" + (file.getEntry("absent") == null));
            ZipEntry entry = file.getEntry("demo/中文.txt");
            System.out.println("@@jar/entry=" + entry.getName() + "/" + entry.getSize() + "/" + entry.getMethod());
            try (InputStream in = file.getInputStream(entry)) {
                int sum = 0;
                for (int b; (b = in.read()) >= 0;) sum += b;
                System.out.println("@@jar/content=" + sum);
            }
        }
        System.out.println("@@jar/main=" + Helper.name());
        System.out.println("@@jar/args=" + java.util.Arrays.toString(args));
        try (InputStream in = JarProbe.class.getResourceAsStream("value.txt")) {
            System.out.println("@@jar/resource=" + in.read() + "/" + in.read());
        }
    }
}
