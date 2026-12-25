// Repeatedly exhaust the same heap. A failed allocation must not poison the next cycle.
public class GcRecoveryProbe {
    static int filled;

    static void fill() {
        filled = 0;
        byte[][] blocks = new byte[256][];
        for (int i = 0; i < blocks.length; i++) {
            blocks[i] = new byte[4096];
            blocks[i][0] = (byte) i;
            filled++;
        }
        throw new AssertionError("expected a 1 MiB heap");
    }

    public static void main(String[] args) {
        byte[] live = new byte[65536];
        for (int round = 0; round < 100; round++) {
            live[0] = (byte) round;
            live[65535] = (byte) ~round;
            try {
                fill();
            } catch (OutOfMemoryError expected) {
                // The fill frame has unwound. A new allocation must now succeed.
                byte[] retry = new byte[65536];
                if (filled < 128 || retry[0] != 0 || retry[65535] != 0 || live[0] != (byte) round
                        || live[65535] != (byte) ~round) {
                    throw new AssertionError("bad recovery " + round);
                }
                live = retry;
            }
        }
        System.out.println("tomato/test/GcRecoveryProbe passed");
    }
}
