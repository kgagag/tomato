import java.io.BufferedReader;
import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;

// The methods run fewer times than the JIT threshold. Only their loops get hot.
public class InitProbe {
    static int starts;
    static int[] progress = new int[1];

    static class Table {
        static final long checksum;
        static {
            starts++;
            long sum = 7;
            for (int i = 1; i <= 25000; i++) sum = sum * 31 + i;
            checksum = mix(sum);
        }

        static long mix(long x) {
            for (int i = 0; i < 12000; i++) x = (x << 5) ^ (x >>> 7) ^ i;
            return x;
        }
    }

    static class Lines {
        static final int checksum;
        static {
            byte[] data = new byte[16387];
            Arrays.fill(data, (byte) 'x');
            data[8191] = '\r';
            data[8192] = '\n';
            data[16384] = (byte) 0xe4;
            data[16385] = (byte) 0xb8;
            data[16386] = (byte) 0xad;
            try (BufferedReader reader = new BufferedReader(new InputStreamReader(
                    new ByteArrayInputStream(data), StandardCharsets.UTF_8))) {
                checksum = reader.readLine().hashCode() ^ reader.readLine().hashCode();
                if (reader.readLine() != null) throw new AssertionError();
            } catch (IOException e) {
                throw new AssertionError(e);
            }
        }
    }

    static class Broken {
        static {
            int[] p = progress;
            for (int i = 0; i < 6000; i++) {
                p[0]++;
                p[0] += 11 / (i - 5000);
            }
        }
        static int value;
    }

    static int caught(int[] state, int divisor) {
        // Only the exception path reads saved. The monitor must also survive OSR.
        Object saved = state;
        synchronized (state) {
            try {
                for (int i = 0; i < 9000; i++) {
                    state[0]++;
                    state[1] += 17 / (i - divisor);
                }
            } catch (ArithmeticException expected) {
                return saved == state ? state[0] + state[1] : -1;
            } finally {
                state[2]++;
            }
        }
        return state[0];
    }

    public static void main(String[] args) {
        int[] state = new int[3];
        System.out.println(caught(state, 6200));
        System.out.println(caught(state, -1));
        System.out.println(state[2]);
        System.out.println(Table.checksum);
        System.out.println(Table.checksum);
        System.out.println(starts);
        System.out.println(Lines.checksum);
        try { System.out.println(Broken.value); }
        catch (ExceptionInInitializerError e) { System.out.println(e.getCause() instanceof ArithmeticException); }
        try { System.out.println(Broken.value); }
        catch (NoClassDefFoundError e) { System.out.println(progress[0]); }
    }
}
