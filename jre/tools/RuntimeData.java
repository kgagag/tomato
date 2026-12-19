import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.net.URI;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.util.StringJoiner;
import java.util.Properties;
import java.nio.file.FileSystem;
import java.nio.file.FileSystems;
import javax.xml.transform.TransformerFactory;

// 在构建用的 JDK 上运行。仓库中的 Java 8 rt.jar 从 java.home/lib 读取这两份数据。
public class RuntimeData {
    public static void main(String[] args) throws Exception {
        Path lib = Paths.get(System.getProperty("java.home"), "lib");
        Path currency = lib.resolve("currency.data");
        if (!Files.exists(currency)) {
            currency = Paths.get(URI.create("jrt:/java.base/java/util/currency.data"));
        }
        Path dest = Files.createDirectories(Paths.get(args[0]));
        String home = System.getenv("TOMATO_JAVA8_HOME");
        if (home != null && !home.isEmpty()) installJava8(Paths.get(home), dest);
        String provider = System.getenv("TOMATO_BCPROV_JAR");
        if (provider != null && !provider.isEmpty()) installProvider(Paths.get(provider), dest);
        if (!Files.isRegularFile(dest.resolve("rt.jar"))) {
            Files.copy(lib.resolve("tzdb.dat"), dest.resolve("tzdb.dat"), StandardCopyOption.REPLACE_EXISTING);
            Files.write(dest.resolve("currency.data"), currencyData(currency));
        }
        // 完整 JDK 自带序列化资源，仅在仓库的精简运行环境中补齐。
        if (!Files.isRegularFile(dest.resolve("resources.jar"))) {
            try (FileSystem jar = FileSystems.newFileSystem(Paths.get(args[1]), (ClassLoader) null)) {
                xmlResources(jar);
            }
        }
    }

    // 可选的 Java 8 扩展。保留同一发行版的提供者、配置和原始策略 JAR。
    private static void installJava8(Path home, Path dest) throws IOException {
        Path lib = home.resolve("jre/lib");
        if (!Files.isRegularFile(lib.resolve("jce.jar"))) lib = home.resolve("lib");
        java.util.List<String> files = new java.util.ArrayList<>();
        java.util.Collections.addAll(files, "jce.jar", "ext/sunjce_provider.jar", "security/java.security",
                "security/policy/limited/US_export_policy.jar", "security/policy/limited/local_policy.jar",
                "security/policy/unlimited/US_export_policy.jar", "security/policy/unlimited/local_policy.jar");
        // JSSE 和 rt.jar 调用彼此的内部 API，必须来自同一版本。读取证书还需要 ICU 数据。
        if (Files.isRegularFile(lib.resolve("jsse.jar"))) {
            java.util.Collections.addAll(files, "jsse.jar", "resources.jar", "security/cacerts",
                    "tzdb.dat", "currency.data", "rt.jar");
        }
        // 差分测试也会从已安装的 bin/lib 构建临时运行库。
        for (String name : new String[]{"charsets.jar", "ext/bcprov.jar"}) {
            if (Files.isRegularFile(lib.resolve(name))) files.add(name);
        }
        for (String name : files) {
            if (!Files.isRegularFile(lib.resolve(name))) throw new IOException("Missing " + lib.resolve(name));
        }
        for (String name : files) {
            Path file = dest.resolve(name);
            Files.createDirectories(file.getParent());
            Files.copy(lib.resolve(name), file, StandardCopyOption.REPLACE_EXISTING);
        }
    }

    // 只修改 Tomato 安装目录中的配置副本，保留原有提供者的顺序。
    private static void installProvider(Path jar, Path dest) throws IOException {
        Path config = dest.resolve("security/java.security");
        Properties properties = new Properties();
        try (java.io.InputStream in = Files.newInputStream(config)) {
            properties.load(in);
        }
        String provider = "org.bouncycastle.jce.provider.BouncyCastleProvider";
        try (java.util.jar.JarFile file = new java.util.jar.JarFile(jar.toFile())) {
            if (file.getJarEntry(provider.replace('.', '/') + ".class") == null)
                throw new IOException("Missing BouncyCastleProvider in " + jar);
        }
        Files.copy(jar, dest.resolve("ext/bcprov.jar"), StandardCopyOption.REPLACE_EXISTING);
        int index = 1;
        while (properties.containsKey("security.provider." + index)) {
            if (provider.equals(properties.getProperty("security.provider." + index))) return;
            index++;
        }
        String entry = "\nsecurity.provider." + index + "=" + provider + "\n";
        Files.write(config, entry.getBytes(java.nio.charset.StandardCharsets.US_ASCII), StandardOpenOption.APPEND);
    }

    // 仓库中的 rt.jar 只含类文件。Java 8 的 XML 序列化器还需要实体表、编码别名和默认输出属性。
    private static void xmlResources(FileSystem jar) throws Exception {
        String dir = "com/sun/org/apache/xml/internal/serializer/";
        Path target = Files.createDirectories(jar.getPath("/" + dir));
        for (String name : new String[]{"Encodings.properties", "XMLEntities.properties", "HTMLEntities.properties"}) {
            try (java.io.InputStream in = ClassLoader.getSystemResourceAsStream(dir + name)) {
                if (in != null) Files.copy(in, target.resolve(name), StandardCopyOption.REPLACE_EXISTING);
                else Files.copy(Paths.get(URI.create("jrt:/java.xml/" + dir + name)), target.resolve(name),
                        StandardCopyOption.REPLACE_EXISTING);
            }
        }
        Properties defaults = TransformerFactory.newInstance().newTransformer().getOutputProperties();
        Properties xml = new Properties();
        for (String key : defaults.stringPropertyNames()) xml.setProperty(key, defaults.getProperty(key));
        try (java.io.OutputStream out = Files.newOutputStream(target.resolve("output_xml.properties"))) {
            xml.store(out, null);
        }
    }

    // v2 按列存储特殊地区和其他货币。v3 改为逐条存储，国家主表保持不变。
    private static byte[] currencyData(Path file) throws IOException {
        try (DataInputStream in = new DataInputStream(Files.newInputStream(file))) {
            if (in.readInt() != 0x43757244) throw new IOException("Invalid currency.data");
            int version = in.readInt();
            if (version == 2) return Files.readAllBytes(file);
            if (version != 3) throw new IOException("Unsupported currency.data version " + version);

            ByteArrayOutputStream bytes = new ByteArrayOutputStream();
            DataOutputStream out = new DataOutputStream(bytes);
            out.writeInt(0x43757244);
            out.writeInt(2);
            out.writeInt(in.readInt());
            for (int i = 0; i < 26 * 26; i++) out.writeInt(in.readInt());

            int count = in.readInt();
            out.writeInt(count);
            String[] oldCodes = new String[count], newCodes = new String[count];
            // 新旧货币各有小数位数和数字代码。
            int[][] columns = new int[4][count];
            for (int i = 0; i < count; i++) {
                out.writeLong(in.readLong());
                oldCodes[i] = in.readUTF();
                newCodes[i] = in.readUTF();
                for (int[] column : columns) column[i] = in.readInt();
            }
            for (String code : oldCodes) out.writeUTF(code);
            for (String code : newCodes) out.writeUTF(code);
            for (int[] column : columns) for (int value : column) out.writeInt(value);

            count = in.readInt();
            out.writeInt(count);
            StringJoiner codes = new StringJoiner("-");
            int[] digits = new int[count], numbers = new int[count];
            for (int i = 0; i < count; i++) {
                codes.add(in.readUTF());
                digits[i] = in.readInt();
                numbers[i] = in.readInt();
            }
            out.writeUTF(codes.toString());
            for (int value : digits) out.writeInt(value);
            for (int value : numbers) out.writeInt(value);
            if (in.read() != -1) throw new IOException("Unexpected currency.data trailer");
            return bytes.toByteArray();
        }
    }
}
