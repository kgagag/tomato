package tomato.test;

import java.io.*;
import java.nio.charset.StandardCharsets;
import cn.hutool.core.io.FileUtil;
import okio.BufferedSink;
import okio.BufferedSource;
import okio.Okio;
import org.apache.commons.io.FileUtils;
import org.apache.commons.io.FilenameUtils;
import org.apache.commons.io.IOUtils;

public class FileChecks {
    static final String TEXT = "tomato\n中文文件";
    static final File FILE = new File("source.txt");
    static final File COPY = new File("copy.txt");

    static void check(String value) {
        if (!TEXT.equals(value)) throw new AssertionError("UTF-8 round trip");
        System.out.println(value);
    }

    public static class CommonsFile {
        public static void main(String[] args) throws Exception {
            FileUtils.writeStringToFile(FILE, TEXT, StandardCharsets.UTF_8);
            FileUtils.copyFile(FILE, COPY);
            check(FileUtils.readFileToString(COPY, StandardCharsets.UTF_8));
        }
    }

    public static class CommonsStream {
        public static void main(String[] args) throws Exception {
            try (OutputStream out = new FileOutputStream(FILE)) {
                IOUtils.write(TEXT, out, "UTF-8");
            }
            try (InputStream in = new FileInputStream(FILE); OutputStream out = new FileOutputStream(COPY)) {
                IOUtils.copy(in, out);
            }
            try (InputStream in = new FileInputStream(COPY)) {
                check(new String(IOUtils.toByteArray(in), "UTF-8"));
            }
        }
    }

    public static class CommonsPath {
        public static void main(String[] args) {
            String path = FilenameUtils.normalize("report/tmp/../番茄.xlsx", true);
            System.out.println(path + "/" + FilenameUtils.getExtension(path));
        }
    }

    public static class OkioFile {
        public static void main(String[] args) throws Exception {
            try (BufferedSink out = Okio.buffer(Okio.sink(FILE))) {
                out.writeUtf8(TEXT);
            }
            try (BufferedSource in = Okio.buffer(Okio.source(FILE))) {
                check(in.readUtf8());
            }
        }
    }

    public static class HutoolFile {
        public static void main(String[] args) {
            FileUtil.writeUtf8String(TEXT, FILE);
            FileUtil.copy(FILE, COPY, false);
            check(FileUtil.readUtf8String(COPY));
        }
    }
}
