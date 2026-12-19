import java.awt.*;
import java.awt.image.BufferedImage;
import java.io.*;

// 仅打包时使用本机 JDK 的字体。每个字符保存一张 24 × 40 的灰度字形。
public class BuildGlyphs {
    public static void main(String[] args) throws IOException {
        BufferedImage image = new BufferedImage(24, 40, BufferedImage.TYPE_INT_RGB);
        Graphics2D g = image.createGraphics();
        g.setRenderingHint(RenderingHints.KEY_TEXT_ANTIALIASING, RenderingHints.VALUE_TEXT_ANTIALIAS_ON);
        g.setFont(new Font(Font.MONOSPACED, Font.BOLD, 34));
        try (OutputStream out = new BufferedOutputStream(new FileOutputStream(args[0]))) {
            for (char c = 32; c < 127; c++) {
                g.setColor(Color.WHITE);
                g.fillRect(0, 0, 24, 40);
                g.setColor(Color.BLACK);
                g.drawString(String.valueOf(c), (24 - g.getFontMetrics().charWidth(c)) / 2, 31);
                for (int y = 0; y < 40; y++)
                    for (int x = 0; x < 24; x++)
                        out.write(image.getRGB(x, y) & 255);
            }
        } finally {
            g.dispose();
        }
    }
}
