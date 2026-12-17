package tomato.test;

public class ReflectNestedTest {
    static class Nested {}

    public static int test() {
        Class<?> owner = ReflectNestedTest.class;
        Class<?> anon = new Object() {}.getClass();
        return Nested.class.getDeclaringClass() == owner && Nested.class.isMemberClass()
                && "Nested".equals(Nested.class.getSimpleName())
                && anon.getEnclosingClass() == owner && anon.isAnonymousClass()
                && "ReflectNestedTest".equals(owner.getSimpleName()) ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
