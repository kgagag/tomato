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

    public static int testDifferentReceivers() {
        Parent a = new Parent();
        Child b = new Child();
        a.setParentValue(10);
        b.setParentValue(20);
        b.setChildValue(30);
        a.setParentValue(40);
        return a.parentValue() == 40 && b.parentValue() == 20 && b.childValue() == 30
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Result.check("FieldHidingTest", test());
        Result.check("FieldHidingTest", testDifferentReceivers(), "testDifferentReceivers");
    }
}
