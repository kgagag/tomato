package tomato.test;

public class FieldDescriptorTest {
    // javac 给非静态内部类 Child 生成 this$0 外部引用。
    // 父类故意使用同名 int 字段，让 Child.this$0:I 必须沿继承链查找。
    static class Parent {
        int this$0;
    }

    class Child extends Parent {
        FieldDescriptorTest outer() { return FieldDescriptorTest.this; }
    }

    public int test() {
        Child child = new Child();
        Parent parent = child;
        parent.this$0 = 11;
        if (child.this$0 != 11) return Result.FAILED;

        child.this$0 = 33;
        return parent.this$0 == 33 && child.outer() == this
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (new FieldDescriptorTest().test() != Result.SUCCESS) throw new AssertionError();
    }
}
