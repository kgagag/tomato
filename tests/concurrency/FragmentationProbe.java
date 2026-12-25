// With a 2 MiB heap the unused tail is smaller than 900 KiB.
// Keep every other array live, so none of the freed 4 KiB blocks are adjacent.
public class FragmentationProbe {
    static final byte[][] blocks = new byte[320][];

    static int touch(byte[] data, int i, int value) {
        data[i] = (byte) value;
        return data[i] & 255;
    }

    public static void main(String[] args) {
        byte[] warm = new byte[64];
        for (int i = 0; i < 2000; i++) touch(warm, i & 63, i);
        for (int i = 0; i < blocks.length; i++) {
            blocks[i] = new byte[4096];
            blocks[i][0] = (byte) i;
            blocks[i][4095] = (byte) ~i;
        }
        for (int i = 0; i < blocks.length; i += 2) blocks[i] = null;
        System.gc();

        byte[] large = new byte[900 * 1024];
        for (int i = 0; i < large.length; i += 1019) {
            if (large[i] != 0 || touch(large, i, i) != (i & 255))
                throw new AssertionError("write " + i);
        }
        System.arraycopy(large, 0, large, 7, large.length - 7);
        System.gc();
        for (int i = 0; i < large.length - 7; i += 1019) {
            if (large[i + 7] != (byte) i) throw new AssertionError("copy " + i);
        }
        for (int i = 1; i < blocks.length; i += 2) {
            byte[] b = blocks[i];
            if (b[0] != (byte) i || b[4095] != (byte) ~i) throw new AssertionError("live " + i);
        }
        System.out.println("tomato/test/FragmentationProbe passed");
    }
}
