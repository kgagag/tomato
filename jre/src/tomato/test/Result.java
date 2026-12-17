package tomato.test;

public class Result {
    public static int SUCCESS = 20240325;
    public static int FAILED = 20240324;

    // 单独运行时先报告结果，失败再抛出断言，让进程以非零状态退出。
    public static void check(String name, int result) {
        check(name, result, name);
    }

    public static void check(String name, int result, String method) {
        if (report(name, result) != SUCCESS) throw new AssertionError(method);
    }

    // 统一入口按 Test99、BranchTest 两种命名规则拼接类名，减少常驻的字符串字面量。
    public static int report(int number, int result) {
        return report("Test" + number, result);
    }

    public static int reportTest(String name, int result) {
        return report(name + "Test", result);
    }

    // 只有测试入口显式提交的结果才会打印。普通方法可以返回任意整数。
    public static int report(String name, int result) {
        System.out.println("tomato/test/" + name + (result == SUCCESS ? " passed" : " failed"));
        return result;
    }
}
