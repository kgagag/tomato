package tomato.test;

import java.lang.reflect.Array;

public class ReflectArrayMatrixTest {
    // 检查实际分配的每一层，包括行之间是否独立，以及未分配的引用是否为 null。
    private static boolean check(Object array, int[] shape, int depth, Class<?> component) {
        if (Array.getLength(array) != shape[depth]) return false;
        if (depth + 1 == shape.length) {
            if (!component.isPrimitive()) {
                for (Object element : (Object[]) array) if (element != null) return false;
            }
            return true;
        }
        Object[] rows = (Object[]) array;
        for (int i = 0; i < rows.length; i++) {
            if (rows[i] == null || (i > 0 && rows[i] == rows[i - 1])) return false;
            if (!check(rows[i], shape, depth + 1, component)) return false;
        }
        return true;
    }

    private static void run(boolean trace) {
        Class<?>[] types = {boolean.class, byte.class, char.class, short.class, int.class,
                long.class, float.class, double.class, Object.class, String.class, Runnable.class,
                int[].class, String[].class, Object[].class, double[][].class, int[][][].class};
        int[][] shapes = {
                {0}, {1}, {3}, {0, 2}, {2, 0}, {1, 3}, {3, 1}, {2, 3}, {3, 2},
                {0, 1, 2}, {1, 0, 2}, {1, 2, 0}, {1, 2, 3}, {2, 1, 3}, {2, 3, 1},
                {2, 2, 2}, {1, 2, 0, 3}, {2, 1, 3, 2},
                {-1}, {0, -1}, {-1, 0}, {1, -1}, {0, 0, -2}, {2, -1, 3}, {1, 2, -3}
        };
        for (Class<?> type : types) {
            for (int i = 0; i < shapes.length; i++) {
                int[] shape = shapes[i];
                boolean negative = false;
                for (int n : shape) if (n < 0) negative = true;
                boolean ok;
                String actual;
                try {
                    Object array = Array.newInstance(type, shape);
                    Class<?> leaf = array.getClass();
                    actual = leaf.getName();
                    for (int n : shape) leaf = leaf.getComponentType();
                    ok = !negative && leaf == type && check(array, shape, 0, type);
                } catch (NegativeArraySizeException expected) {
                    actual = expected.getClass().getName();
                    ok = negative;
                }
                if (trace || !ok) System.out.println("@@array/" + type.getName() + "/" + i + "=" + actual);
                Result.report("ReflectArrayMatrixTest", ok ? Result.SUCCESS : Result.FAILED);
                if (!ok) throw new AssertionError(actual);
            }
        }
    }

    public static void test() { run(false); }
    public static void main(String[] args) { run(true); }
}
