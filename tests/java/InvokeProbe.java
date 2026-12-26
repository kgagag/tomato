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

    interface Required { int value(); }
    interface Refined extends Op, Required {
        default int value() { return 42; }
    }
    static class RefinedOp implements Refined {}
    static class InheritedOp extends RefinedOp {}
    static class ClassWins extends OverrideOp implements Refined {
        ClassWins() { super(99); }
    }

    // 同一个父接口 Method 在不同接收者上应与普通接口调用选择相同的实现。
    static void reflectDefaults() throws ReflectiveOperationException {
        java.lang.reflect.Method base = Base.class.getMethod("value");
        System.out.println("@@invoke/base=" + base.invoke(new DefaultOp()));
        Op refined = new InheritedOp();
        System.out.println("@@invoke/refined=" + base.invoke(refined));
        System.out.println("@@invoke/classWins=" + base.invoke(new ClassWins()));
        System.out.println("@@invoke/abstract=" + Required.class.getMethod("value").invoke(refined));
    }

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

    public static void main(String[] args) throws ReflectiveOperationException {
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
        reflectDefaults();
    }
}
