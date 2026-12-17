package tomato.test;

import java.lang.reflect.Array;

public class ArrayDescriptorTest {
    // 曾经先得到无效的 Class，随后在分配数组时触发 Rust panic。
    public static int testIncompleteClass() {
        try {
            Array.newInstance(Class.forName("[L"), 1);
            return Result.FAILED;
        } catch (ClassNotFoundException expected) {
            return "[L".equals(expected.getMessage()) ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static int testInvalidNames() {
        String[] names = {"[", "[[", "[V", "[X", "[IJ", "[I;", "[L;", "[Ljava.lang.String",
                "[Ljava.lang.String;;", "[Ljava/lang/String;", "java/lang/String", "java.lang.String[]"};
        for (String name : names) {
            try {
                Class.forName(name, false, null);
                return Result.FAILED;
            } catch (ClassNotFoundException expected) {
                // 每次查找都应失败，不能留下无效的 Class 对象。
            }
        }
        return Result.SUCCESS;
    }

    public static int testValidNames() throws ClassNotFoundException {
        return Class.forName("[I") == int[].class
                && Class.forName("[[D") == double[][].class
                && Class.forName("[[Ljava.lang.String;") == String[][].class
                && Class.forName("[Ltomato.test.ArrayDescriptorTest;") == ArrayDescriptorTest[].class
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testRankLimit() throws ClassNotFoundException {
        StringBuilder prefix = new StringBuilder();
        for (int i = 0; i < 255; i++) prefix.append('[');
        Class<?> type = Class.forName(prefix + "I");
        if (Array.newInstance(int.class, new int[255]).getClass() != type) return Result.FAILED;
        try {
            Class.forName(prefix + "[I");
            return Result.FAILED;
        } catch (ClassNotFoundException expected) {
            try {
                Array.newInstance(type, 1);
                return Result.FAILED;
            } catch (IllegalArgumentException tooMany) {
                return Result.SUCCESS;
            }
        }
    }

    public static int testDimensions() {
        int caught = 0;
        try { Array.newInstance(null, 1, 2); } catch (NullPointerException expected) { caught++; }
        try { Array.newInstance(int.class, (int[]) null); } catch (NullPointerException expected) { caught++; }
        try { Array.newInstance(int.class, new int[0]); } catch (IllegalArgumentException expected) { caught++; }
        try { Array.newInstance(int.class, new int[256]); } catch (IllegalArgumentException expected) { caught++; }
        try { Array.newInstance(int[].class, new int[255]); } catch (IllegalArgumentException expected) { caught++; }
        try { Array.newInstance(void.class, 1, 2); } catch (IllegalArgumentException expected) { caught++; }
        return caught == 6 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) throws ClassNotFoundException {
        Result.check("ArrayDescriptorTest", testIncompleteClass(), "testIncompleteClass");
        Result.check("ArrayDescriptorTest", testInvalidNames(), "testInvalidNames");
        Result.check("ArrayDescriptorTest", testValidNames(), "testValidNames");
        Result.check("ArrayDescriptorTest", testRankLimit(), "testRankLimit");
        Result.check("ArrayDescriptorTest", testDimensions(), "testDimensions");
    }
}
