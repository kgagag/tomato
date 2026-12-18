package tomato.test;

import java.util.Arrays;
import java.util.zip.DataFormatException;
import java.util.zip.Deflater;
import java.util.zip.Inflater;

public class ZipProbe {
    public static void main(String[] args) throws Exception {
        for (boolean raw : new boolean[]{false, true}) {
            for (int level : new int[]{0, 1, 9}) {
                Deflater encoder = new Deflater(level, raw);
                Inflater decoder = new Inflater(raw);
                try {
                    for (int n : new int[]{0, 1, 31, 256, 8193}) {
                        byte[] source = new byte[n];
                        for (int i = 0; i < n; i++) source[i] = (byte) (i * i + 31 * i);
                        encoder.reset();
                        encoder.setInput(source);
                        encoder.finish();
                        byte[] compressed = new byte[n + 128];
                        int end = 3;
                        while (!encoder.finished()) {
                            int written = encoder.deflate(compressed, end, Math.min(113, compressed.length - end));
                            if (written == 0 && !encoder.finished()) throw new AssertionError("deflate stalled");
                            end += written;
                        }
                        decoder.reset();
                        decoder.setInput(compressed, 3, end - 3);
                        byte[] plain = new byte[n + 2];
                        int pos = 1;
                        while (!decoder.finished()) {
                            int written = decoder.inflate(plain, pos, Math.min(97, plain.length - pos));
                            if (written == 0 && !decoder.finished()) throw new AssertionError("inflate stalled");
                            pos += written;
                        }
                        if (pos != n + 1 || !Arrays.equals(source, Arrays.copyOfRange(plain, 1, pos)))
                            throw new AssertionError("round trip");
                        System.out.println("@@zip/" + raw + "/" + level + "/" + n + "="
                                + encoder.getBytesRead() + "/" + decoder.getBytesWritten() + "/" + decoder.getRemaining());
                    }
                } finally {
                    encoder.end();
                    decoder.end();
                }
            }
        }
        Inflater invalid = new Inflater();
        try {
            invalid.setInput(new byte[]{1, 2, 3});
            invalid.inflate(new byte[16]);
            throw new AssertionError("invalid header");
        } catch (DataFormatException expected) {
            System.out.println("@@zip/invalid=true");
        } finally {
            invalid.end();
        }
    }
}
