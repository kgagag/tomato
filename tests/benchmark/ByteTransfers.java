import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.util.Arrays;
import java.util.zip.CRC32;

// Different, unaligned offsets exercise both ends of the bulk transfer.
public final class ByteTransfers {
    static final int N = 65537;

    static int roundTrip(File file, byte[] src, byte[] dst) {
        try {
            try (FileOutputStream out = new FileOutputStream(file)) {
                out.write(src, 3, N);
            }
            try (FileInputStream in = new FileInputStream(file)) {
                int n = 0;
                while (n < N) {
                    int count = in.read(dst, n + 1, N - n);
                    if (count <= 0) throw new AssertionError(n);
                    n += count;
                }
                if (in.read() != -1) throw new AssertionError("trailing data");
            }
            return dst[1] + dst[N];
        } catch (IOException e) {
            throw new RuntimeException(e);
        }
    }

    public static void main(String[] args) throws IOException {
        if (args.length == 0) return;
        File file = new File(args[0]);
        if (!file.createNewFile()) throw new IOException("Benchmark file already exists");
        try {
            byte[] src = new byte[N + 8], dst = new byte[N + 8];
            for (int i = 0; i < src.length; i++) src[i] = (byte)(i * 31 + 9);
            CRC32 crc = new CRC32();
            Compare.measure("crc", () -> {
                crc.reset();
                crc.update(src, 3, N);
                return (int)crc.getValue();
            });
            Compare.measure("file", () -> roundTrip(file, src, dst));
            if (!Arrays.equals(Arrays.copyOfRange(src, 3, N + 3), Arrays.copyOfRange(dst, 1, N + 1))
                    || dst[0] != 0 || dst[N + 1] != 0)
                throw new AssertionError("byte range");
        } finally {
            if (!file.delete()) throw new IOException("Cannot remove benchmark file");
        }
    }
}
