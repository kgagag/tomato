package tomato.test;

public class InvokeProbe {
    interface Base {
        default int value() { return 7; }
    }
    interface Op extends Base {}
    static class DefaultOp implements Op {}
    static class OverrideOp implements Op {
        final int n;
        OverrideOp(int n) { this.n = n; }
        public int value() { return n; }
    }

    static int call(Op op) { return op.value(); }

    // 初始化期间递归调用一次，随后初始化失败。下一次调用不能复用已失效的目标。
    static class Broken {
        static int marker = fail();
        static int fail() {
            callBroken();
            throw new IllegalStateException();
        }
        static int value() { return 42; }
    }
    static int callBroken() { return Broken.value(); }

    public static void main(String[] args) {
        Op first = new DefaultOp();
        Op[] ops = {first, new OverrideOp(10), new OverrideOp(20), first, null, first};
        for (int i = 0; i < ops.length; i++) {
            try {
                System.out.println("@@invoke/interface" + i + "=" + call(ops[i]));
            } catch (NullPointerException e) {
                System.out.println("@@invoke/interface" + i + "=NullPointerException");
            }
        }
        for (int i = 0; i < 2; i++) {
            try {
                throw new AssertionError(callBroken());
            } catch (ExceptionInInitializerError | NoClassDefFoundError e) {
                System.out.println("@@invoke/init" + i + "=" + e.getClass().getName());
            }
            float n = Float.intBitsToFloat(i == 0 ? 0x80000000 : 0x3f800000);
            System.out.println("@@invoke/native" + i + "=" + Float.floatToRawIntBits(n));
        }
    }
}
