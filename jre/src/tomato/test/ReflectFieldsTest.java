package tomato.test;

import java.lang.reflect.Field;
import java.lang.reflect.Modifier;

public class ReflectFieldsTest {
    private static boolean initialized;

    static class Record {
        static { initialized = true; }
        private final long id = 42;
        public String[] words;
    }

    public static int test() {
        try {
            Class<?> type = Record.class;
            Field field = type.getDeclaredField(new String("id"));
            if (field.getType() != long.class || field.getDeclaringClass() != type
                    || !Modifier.isPrivate(field.getModifiers()) || !Modifier.isFinal(field.getModifiers())
                    || type.getDeclaredFields().length != 2
                    || type.getDeclaredField("words").getType() != String[].class) return Result.FAILED;
            try {
                type.getDeclaredField("missing");
                return Result.FAILED;
            } catch (NoSuchFieldException expected) {
                return !initialized ? Result.SUCCESS : Result.FAILED;
            }
        } catch (NoSuchFieldException unexpected) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
