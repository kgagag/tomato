package tomato.test;

public class StaticFieldDescriptorTest {
    static class Parent {
        static int $assertionsDisabled;
    }

    static class Child extends Parent {
        // 让 javac 在 Child 中生成同名的静态 boolean 字段。
        static void check(int n) { assert n >= 0; }
    }

    public static int test() {
        Child.check(11);
        Parent.$assertionsDisabled = 11;
        // 两条指令都引用 Child.$assertionsDisabled:I，应跳过 Child 的 Z 字段。
        if (Child.$assertionsDisabled != 11) return Result.FAILED;
        Child.$assertionsDisabled = 33;
        return Parent.$assertionsDisabled == 33 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
