package tomato.test;

import java.io.Serializable;

public class TypeMatrixTest {
    interface Tag {}
    interface SubTag extends Tag {}
    static class Base {}
    static class Child extends Base implements SubTag {}
    static class Other implements Tag {}

    // 只在本轮测试期间持有输入对象，跑完后允许小堆回收。
    private final Object[] inputs = {
        null, new Object(), new Base(), new Child(), new Other(), "tomato",
        new int[0], new long[0], new Object[0], new Child[0], new Tag[0],
        new int[0][], new Child[0][], new String[0][]
    };

    // 显式写出目标类型，让 javac 生成各自的 instanceof 和 checkcast。
    private static boolean instance(Object value, int target) {
        switch (target) {
            case 0: return value instanceof Object;
            case 1: return value instanceof Tag;
            case 2: return value instanceof Base;
            case 3: return value instanceof Child;
            case 4: return value instanceof String;
            case 5: return value instanceof Cloneable;
            case 6: return value instanceof Serializable;
            case 7: return value instanceof int[];
            case 8: return value instanceof Object[];
            case 9: return value instanceof Tag[];
            case 10: return value instanceof Base[];
            case 11: return value instanceof Child[];
            case 12: return value instanceof Object[][];
            case 13: return value instanceof Cloneable[];
            default: throw new AssertionError();
        }
    }

    private static Object cast(Object value, int target) {
        switch (target) {
            case 0: return (Object) value;
            case 1: return (Tag) value;
            case 2: return (Base) value;
            case 3: return (Child) value;
            case 4: return (String) value;
            case 5: return (Cloneable) value;
            case 6: return (Serializable) value;
            case 7: return (int[]) value;
            case 8: return (Object[]) value;
            case 9: return (Tag[]) value;
            case 10: return (Base[]) value;
            case 11: return (Child[]) value;
            case 12: return (Object[][]) value;
            case 13: return (Cloneable[]) value;
            default: throw new AssertionError();
        }
    }

    private int check(int row, Class<?> target, int i, boolean expected, boolean trace) {
        Object v = inputs[i];
        boolean canCast = expected || v == null;
        int bits = instance(v, row) ? 1 : 0;
        if (target.isInstance(v)) bits |= 2;
        if (v != null && target.isAssignableFrom(v.getClass())) bits |= 4;
        try {
            if (cast(v, row) == v) bits |= 8;
        } catch (ClassCastException rejected) {
            // 不兼容时保留 0。
        }
        try {
            if (target.cast(v) == v) bits |= 16;
        } catch (ClassCastException rejected) {
            // Class.cast 也应拒绝不兼容的值。
        }
        int wanted = (expected ? 7 : 0) | (canCast ? 24 : 0);
        if (trace || bits != wanted) {
            StringHelper.print20240503("@@type/" + row + "/" + i + "=" + bits);
        }
        int result = bits == wanted ? Result.SUCCESS : Result.FAILED;
        return Result.report("TypeMatrixTest", result);
    }

    private void row(boolean trace, int row, Class<?> target, int... accepted) {
        boolean[] expected = new boolean[inputs.length];
        for (int i : accepted) expected[i] = true;
        for (int i = 0; i < inputs.length; i++) {
            if (check(row, target, i, expected[i], trace) != Result.SUCCESS) throw new AssertionError();
        }
    }

    private void run(boolean trace) {
        row(trace, 0, Object.class, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13);
        row(trace, 1, Tag.class, 3, 4);
        row(trace, 2, Base.class, 2, 3);
        row(trace, 3, Child.class, 3);
        row(trace, 4, String.class, 5);
        row(trace, 5, Cloneable.class, 6, 7, 8, 9, 10, 11, 12, 13);
        row(trace, 6, Serializable.class, 5, 6, 7, 8, 9, 10, 11, 12, 13);
        row(trace, 7, int[].class, 6);
        row(trace, 8, Object[].class, 8, 9, 10, 11, 12, 13);
        row(trace, 9, Tag[].class, 9, 10);
        row(trace, 10, Base[].class, 9);
        row(trace, 11, Child[].class, 9);
        row(trace, 12, Object[][].class, 12, 13);
        row(trace, 13, Cloneable[].class, 11, 12, 13);
    }

    public static void test() { new TypeMatrixTest().run(false); }

    public static void main(String[] args) { new TypeMatrixTest().run(true); }
}
