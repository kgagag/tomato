package tomato.test;

public class BranchTest {
    // iinc 占三个字节，iload_0 占一个，让 switch 指令本身位于偏移量 4。
    private static int dense(int key) {
        key++;
        switch (key) {
            case 1: return 11;
            case 2: return 12;
            case 3: return 13;
            default: return -1;
        }
    }

    private static int sparse(int key) {
        key++;
        switch (key) {
            case -99: return 1;
            case 101: return 2;
            default: return -1;
        }
    }

    public static int testIntLoop() {
        int n = 0;
        do { n++; } while (n < 4);
        do { n--; } while (n != 1);
        do { n++; } while (n <= 2);
        do { n--; } while (n >= 2);
        return n == 1 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testReferenceLoop() {
        Object target = new Object();
        Object value = null;
        int n = 0;
        do {
            n++;
            if (n == 2) value = target;
        } while (value != target);
        do {
            n++;
            if (n == 4) value = null;
        } while (value != null);
        return n == 4 ? Result.SUCCESS : Result.FAILED;
    }

    public static int testSwitch() {
        return dense(0) == 11 && dense(1) == 12 && dense(2) == 13 && dense(3) == -1
                && sparse(-100) == 1 && sparse(100) == 2 && sparse(0) == -1
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (testIntLoop() != Result.SUCCESS) throw new AssertionError("testIntLoop");
        if (testReferenceLoop() != Result.SUCCESS) throw new AssertionError("testReferenceLoop");
        if (testSwitch() != Result.SUCCESS) throw new AssertionError("testSwitch");
    }
}
