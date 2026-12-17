package tomato.test;

import java.security.AccessController;
import java.security.PrivilegedAction;

public class AccessControllerTest {
    static class Task implements PrivilegedAction<String> {
        int calls;

        public String run() {
            if (++calls > 1) throw new IllegalStateException();
            return "done";
        }
    }

    public static int test() {
        Task task = new Task();
        if (!"done".equals(AccessController.doPrivileged(task)) || task.calls != 1) {
            return Result.FAILED;
        }
        try {
            AccessController.doPrivileged(task);
            return Result.FAILED;
        } catch (IllegalStateException expected) {
            if (task.calls != 2) return Result.FAILED;
        }
        try {
            AccessController.doPrivileged((PrivilegedAction<String>) null);
            return Result.FAILED;
        } catch (NullPointerException expected) {
            return Result.SUCCESS;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
