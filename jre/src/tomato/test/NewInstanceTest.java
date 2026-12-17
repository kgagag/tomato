package tomato.test;

public class NewInstanceTest {
    private final int id;

    public NewInstanceTest(int id) { this.id = id; }

    public static int test() {
        try {
            NewInstanceTest v = NewInstanceTest.class.getDeclaredConstructor(int.class).newInstance(42);
            return v.id == 42 ? Result.SUCCESS : Result.FAILED;
        } catch (ReflectiveOperationException failure) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
