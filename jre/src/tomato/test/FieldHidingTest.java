package tomato.test;

public class FieldHidingTest {
    static class Parent {
        private int value;

        void setParentValue(int n) { value = n; }
        int parentValue() { return value; }
    }

    static class Child extends Parent {
        private int value;

        void setChildValue(int n) { value = n; }
        int childValue() { return value; }
    }

    public static int test() {
        Child child = new Child();
        child.setParentValue(11);
        child.setChildValue(22);
        if (child.parentValue() != 11 || child.childValue() != 22) {
            return Result.FAILED;
        }
        child.setParentValue(33);
        return child.parentValue() == 33 && child.childValue() == 22
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
