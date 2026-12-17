package tomato.test;

import java.lang.reflect.Field;

public class FieldAccessTest {
    public int value;

    public static int test() {
        try {
            Field field = FieldAccessTest.class.getField("value");
            FieldAccessTest instance = new FieldAccessTest();
            field.set(instance, 42);
            return instance.value == 42 && field.get(instance).equals(42) ? Result.SUCCESS : Result.FAILED;
        } catch (ReflectiveOperationException failure) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
