package java.awt;

// 无图形界面的 sRGB 颜色值，避免加载宿主机的窗口工具包。
public class Color implements java.io.Serializable, Transparency {
    private static final long serialVersionUID = 118526816881161077L;
    public static final Color white = new Color(0xffffff), WHITE = white;
    public static final Color lightGray = new Color(0xc0c0c0), LIGHT_GRAY = lightGray;
    public static final Color gray = new Color(0x808080), GRAY = gray;
    public static final Color darkGray = new Color(0x404040), DARK_GRAY = darkGray;
    public static final Color black = new Color(0), BLACK = black;
    public static final Color red = new Color(0xff0000), RED = red;
    public static final Color pink = new Color(0xffafaf), PINK = pink;
    public static final Color orange = new Color(0xffc800), ORANGE = orange;
    public static final Color yellow = new Color(0xffff00), YELLOW = yellow;
    public static final Color green = new Color(0x00ff00), GREEN = green;
    public static final Color magenta = new Color(0xff00ff), MAGENTA = magenta;
    public static final Color cyan = new Color(0x00ffff), CYAN = cyan;
    public static final Color blue = new Color(0x0000ff), BLUE = blue;

    private final int value;
    public Color(int rgb) { this(rgb, false); }
    public Color(int rgb, boolean alpha) { value = alpha ? rgb : rgb | 0xff000000; }
    public Color(int r, int g, int b) { this(r, g, b, 255); }
    public Color(int r, int g, int b, int a) {
        if (((r | g | b | a) & ~255) != 0) throw new IllegalArgumentException("Color component out of range");
        value = a << 24 | r << 16 | g << 8 | b;
    }
    public int getRGB() { return value; }
    public int getAlpha() { return getRGB() >>> 24; }
    public int getRed() { return getRGB() >> 16 & 255; }
    public int getGreen() { return getRGB() >> 8 & 255; }
    public int getBlue() { return getRGB() & 255; }
    public int getTransparency() {
        return getAlpha() == 255 ? OPAQUE : getAlpha() == 0 ? BITMASK : TRANSLUCENT;
    }
    public static Color decode(String value) { return new Color(Integer.decode(value)); }
    public int hashCode() { return value; }
    public boolean equals(Object o) { return o instanceof Color && getRGB() == ((Color) o).getRGB(); }
    public String toString() {
        return getClass().getName() + "[r=" + getRed() + ",g=" + getGreen() + ",b=" + getBlue() + "]";
    }
}
