package tomato.test;

import java.util.BitSet;

public class BitSetTest {
    public static int test() {
        BitSet flags = new BitSet();
        flags.set(62, 67);
        flags.clear(64);
        flags.flip(120);
        return flags.cardinality() == 5 && flags.nextClearBit(62) == 64
                && flags.nextSetBit(67) == 120 && flags.length() == 121
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
