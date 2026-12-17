package tomato.test;

// 输出实际计算值。所有操作数在运行时传入，避免 javac 常量折叠。
public class ArithmeticProbe {
    private static void emit(String kind, int index, long[] values) {
        String[] ops = {"add", "sub", "mul", "div", "rem", "and", "or", "xor", "shl", "shr", "ushr"};
        for (int i = 0; i < ops.length; i++) {
            StringHelper.print20240503("@@arith/" + kind + "/" + index + "/" + ops[i] + "=" + values[i]);
        }
    }

    private static void ints(int index, int x, int y) {
        emit("int", index, new long[]{x+y, x-y, x*y, x/y, x%y, x&y, x|y, x^y, x<<y, x>>y, x>>>y});
    }

    private static void longs(int index, long x, long y) {
        emit("long", index, new long[]{x+y, x-y, x*y, x/y, x%y, x&y, x|y, x^y, x<<y, x>>y, x>>>y});
    }

    public static void main(String[] args) {
        int[] x = {Integer.MIN_VALUE, Integer.MAX_VALUE, -7, 7, -1, 1, 0, 65537, -123456789, 0x55555555};
        long[] z = {Long.MIN_VALUE, Long.MAX_VALUE, -7, 7, -1, 1, 0, 4294967297L,
                -9007199254740993L, 0x5555555555555555L};
        int[] y = {-1, 1, 3, -3, 31, 32, -33, 63, 64, 65};
        for (int i = 0; i < y.length; i++) {
            ints(i, x[i], y[i]);
            longs(i, z[i], y[i]);
        }
    }
}
