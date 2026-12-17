package tomato.test;

public class SystemIdentityTest {
    static class Key {
        public int hashCode() {
            return System.identityHashCode(this) ^ 1;
        }
    }

    public static int test() {
        Object value = new Key();
        int id = System.identityHashCode(value);
        Object plain = new Object();
        return id == System.identityHashCode(value) && id != value.hashCode()
                && System.identityHashCode(plain) == plain.hashCode()
                && System.identityHashCode(null) == 0 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
