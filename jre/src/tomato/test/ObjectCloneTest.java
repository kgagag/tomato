package tomato.test;

public class ObjectCloneTest {
    static class Parent implements Cloneable {
        static int calls;
        private long id = 0x12345678abcdef12L;

        Parent() {
            calls++;
        }

        long id() {
            return id;
        }

        Object copy() throws CloneNotSupportedException {
            return super.clone();
        }
    }

    static class Child extends Parent {
        int n;
        Object data = new Object();
    }

    public static int test() {
        Child original = new Child();
        int calls = Parent.calls;
        original.n = 42;
        try {
            Child copy = (Child) original.copy();
            if (copy == original || copy.n != 42 || copy.id() != original.id()
                    || copy.data != original.data || Parent.calls != calls) return Result.FAILED;
            copy.n++;
            if (original.n != 42) return Result.FAILED;
        } catch (CloneNotSupportedException unexpected) {
            return Result.FAILED;
        }
        try {
            new ObjectCloneTest().clone();
            return Result.FAILED;
        } catch (CloneNotSupportedException expected) {
            return Result.SUCCESS;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
