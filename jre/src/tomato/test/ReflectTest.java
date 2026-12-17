package tomato.test;

public class ReflectTest {
    public static int test() {
        return java.util.List.class.isInterface() && !String.class.isInterface()
                && Integer.class.getSuperclass() == Number.class
                && int.class.getSuperclass() == null && Object.class.getSuperclass() == null
                && String[].class.getSuperclass() == Object.class ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
