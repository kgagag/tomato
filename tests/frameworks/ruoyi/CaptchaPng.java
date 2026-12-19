package com.ruoyi.tomato;

import java.io.*;
import java.util.Arrays;
import java.util.Random;
import java.util.zip.CRC32;
import java.util.zip.DeflaterOutputStream;

// Tomato 测试包使用的灰度 PNG 编码器。只接收要显示的文字。
final class CaptchaPng {
    private static final int WIDTH = 160, HEIGHT = 60;
    private static final byte[] GLYPHS = new byte[95 * 24 * 40];

    static {
        try (DataInputStream in = new DataInputStream(CaptchaPng.class.getResourceAsStream("/tomato-glyphs.bin"))) {
            in.readFully(GLYPHS);
        } catch (IOException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    static byte[] draw(String text) throws IOException {
        if (text.isEmpty() || text.length() > 6) throw new IllegalArgumentException("Unsupported captcha length");
        Random random = new Random();
        byte[] rows = new byte[HEIGHT * (WIDTH + 1)];
        Arrays.fill(rows, (byte) 247);
        for (int i = 0; i < text.length(); i++) {
            int glyph = text.charAt(i) - 32;
            if (glyph < 0 || glyph >= 95) throw new IllegalArgumentException("Unsupported captcha glyph");
            int left = (2 * i + 1) * WIDTH / (2 * text.length()) - 12;
            int top = 6 + random.nextInt(9);
            double phase = random.nextDouble() * 6.28;
            for (int y = 0; y < 40; y++) {
                int shift = (int) (2 * Math.sin(phase + y / 7.0));
                for (int x = 0; x < 24; x++) {
                    int ink = GLYPHS[(glyph * 40 + y) * 24 + x] & 255;
                    int pos = (top + y) * (WIDTH + 1) + 1 + left + shift + x;
                    rows[pos] = (byte) Math.min(rows[pos] & 255, 24 + ink * 223 / 255);
                }
            }
        }
        for (int i = 0; i < 320; i++) {
            int pos = random.nextInt(rows.length);
            rows[pos] = (byte) Math.min(rows[pos] & 255, 120 + random.nextInt(110));
        }
        // PNG 的每一行以过滤类型 0 开头。
        for (int y = 0; y < HEIGHT; y++) rows[y * (WIDTH + 1)] = 0;
        ByteArrayOutputStream compressed = new ByteArrayOutputStream();
        try (DeflaterOutputStream zip = new DeflaterOutputStream(compressed)) {
            zip.write(rows);
        }
        ByteArrayOutputStream image = new ByteArrayOutputStream();
        DataOutputStream out = new DataOutputStream(image);
        out.writeLong(0x89504e470d0a1a0aL);
        chunk(out, "IHDR", new byte[] {0, 0, 0, (byte) WIDTH, 0, 0, 0, HEIGHT, 8, 0, 0, 0, 0});
        chunk(out, "IDAT", compressed.toByteArray());
        chunk(out, "IEND", new byte[0]);
        return image.toByteArray();
    }

    private static void chunk(DataOutputStream out, String type, byte[] data) throws IOException {
        CRC32 crc = new CRC32();
        crc.update(type.getBytes("US-ASCII"));
        crc.update(data);
        out.writeInt(data.length);
        out.writeBytes(type);
        out.write(data);
        out.writeInt((int) crc.getValue());
    }
}
