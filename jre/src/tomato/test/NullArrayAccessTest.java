package tomato.test;

public class NullArrayAccessTest {
    public static int test() {
        // 数组元素可以是 null，数组引用为 null 时读写才会抛异常。
        Object[] values = {new Object()};
        values[0] = null;
        if (values[0] != null) return Result.FAILED;

        values = null;
        try {
            values[0] = null;
            return Result.FAILED;
        } catch (NullPointerException expected) {
            // 写入失败后继续验证读取。
        }
        try {
            Object value = values[0];
            return Result.FAILED;
        } catch (NullPointerException expected) {
            return Result.SUCCESS;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
