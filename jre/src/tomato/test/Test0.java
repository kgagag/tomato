package tomato.test;

import tomato.test.leetcode.*;

import java.io.IOException;

import static tomato.test.Result.report;
import static tomato.test.Result.reportTest;

public class Test0 {
    public static void main(String[] args) throws IOException {
        //  两个int相加
        report(1, new Test1().test());

        // 两个 float 相加
        report(2, new Test2().test());
        //  两个高精度 double 相加
        report(3, new Test3().test());
        // for 循环
        report(4, new Test4().test());
        // while 循环
        report(5, new Test5().test());
        //递归修改成员变量
        report(6, new Test6().test());

        // 修改成员变量
        report(7, new Test7().test());

        // for 循环执行 100次 invokeVirtual
        report(8, new Test8().test());
        // 7层方法调用栈
        report(9, new Test9().test());

        //测试递归
        report(10, Test10.test());

        //测试 invokestatic 和 putstatic 指令
        report(11, Test11.test());

        //测试 invokevirtual

        report(12, Test12.test());

        // 测试 getfield 指令
        report(13, Test13.test());

        // 测试一维数组赋值读取
        report(14, new Test14().test());

        //   测试多维数组赋值读取
        report(15, new Test15().test());

        report(16, new Test16().test());

        // 测试计算数组长度
        report(18, new Test18().test());
        // 一维数组循环赋值
        report(19, new Test19().test());
        // 多维数组循环赋值
        report(20, new Test20().test());

        // 测试 invikeinterface
        InterfaceTest interfaceTest = new Test22();
        report(22, interfaceTest.test(20240320, 5));
        report(23, new Test23().test());

        //测试数组作为参数
        report(24, new Test24().test(new int[2025], new long[5]) == 2030 ? Result.SUCCESS : Result.FAILED);
        report(25, new Test25().test(new int[]{0, 2025}, new int[]{0, 0, 5}) == 2030 ? Result.SUCCESS : Result.FAILED);

        // 减法
        report(26, new Test26().test(Result.SUCCESS, 0));

        //测试二维数组作为参数
        report(27, new Test27().test(new int[100][100], new int[50][50]));
        report(28, new Test28().test(new int[100][100], new int[50][50]));

        report(29, new Test29().test(new int[][]{{1}}, new int[][]{{2}}));

        //普通继承
        report(30, new Test31().test());
        // 先实现接口后继承
        report(32, new Test33().test(20240320, 5));

        //继承抽象类
        reportTest("Abstrac", new Test34().test(20240320, 5));

        // 力扣 第33 题
        report("LeetCode_33", new LeetCode_33().test());
        // 力扣 第33 题
        report("leetcode/Solution_63", new Solution_63().test());
        //测试多种数据类型入参
        report(35, new Test35().test('1', 3, 4, 5.0f, 6d));

        // 力扣 第31 题
        report("LeetCode_31", new LeetCode_31().test());

        //创建String 对象
        report(37, new Test37().test());
        report(39, new Test39().test());
        report(42, new Test42().test());
        report(40, new Test40().test());
        report(44, new Test44().test());
        report(45, new Test45().test());

        report(47, new Test47().test());

        report(49, new Test49().test());

        report(50, new Test50().test());

        report(51, new Test51().test());

        report(52, new Test52().test());

        report(53, new Test53().test() == 1 ? Result.SUCCESS : Result.FAILED);

        report(55, new Test55().test());

        report(56, new Test56().test());

        report(57, new Test57().test());

        report(58, new Test58().test());

        report(59, new Test59().test());

        report(60, new Test60().test());
        report(61, new Test61().test());
        report(62, new Test62().test());
        report(63, new Test63().test());

        report(64, new Test64().test());

        report(65, new Test65().test());

        //测试 new String
        report(66, new Test66().test());

        //测试substring
        report(67, new Test67().test());
        // 测试 String concat
        report(69, new Test69().test());

        //测试 "+" 拼接字符串
        report(70, new Test70().test());

        // 测试 GC
        report("TestGc", new TestGc().test());
        report("TestGC2", new TestGC2().test());

        report(78, new Test78().test());
        report(79, new Test79().test());
        report(106, new Test106().test());
        report(80, new Test80().test());
        report(81, new Test81().test());
        //测试 String.valueOf()
        report(82, new Test82().test());
        report(83, Test83.test());
        report(110, new Test110().test());
        report(85, new Test85().test());
        report(86, new Test86().test());
        reportTest("MyHashSet", new MyHashSetTest().test());
        //测试 hashMap
        // 测试 hashSet
        report("TestSet", new TestSet().test());
        // 测试 ArrayList
        report("TestList", new TestList().test());
        report("TestList2", new TestList2().test());
        report("CheckCust01", new CheckCust01().test());
        report("CheckCust02", new CheckCust02().test());
        report("CheckCust03", new CheckCust03().test());
        report("CheckCust04", new CheckCust04().test());
        report("CheckCust05", new CheckCust05().test());
        report("CheckCust06", new CheckCust06().test());
        report("CheckCust07", new CheckCust07().test());
        report("CheckCust08", new CheckCust08().test());
        // leetcode 1
        report("leetcode/Solution_1", new Solution_1().test());
        report("leetcode/Solution_3", new Solution_3().test());
        report("TestMap2", new TestMap2().test());
        report(88, new Test88().test());
        reportTest("IntegerHashCode", new IntegerHashCodeTest().test());
        report("IntegerHashCodeTest2", new IntegerHashCodeTest2().test());
        report("TestMap3", new TestMap3().test());
        report("HashCodeTest3", new HashCodeTest3().test());
        report("leetcode/Solution_2710", new Solution_2710().test());
        report("leetcode/Solution_231", new Solution_231().test());
        report("leetcode/Solution_14", new Solution_14().test());
        report("leetcode/Solution_69", new Solution_69().test());
        report("IntTest", new IntTest().test());
        report(89, new Test89().test());
        report(90, new Test90().test());
        report(91, new Test91().test());
        report(92, new Test92().test());

        report("AlphabetSwitch", new AlphabetSwitch().test());
        report("LookupSwitchExample", new LookupSwitchExample().test());
        report(94, new Test94().test());
        report(95, new Test95().test());
        report(97, new Test97().test());
        new SimpleBasicTypeTestRunner().test();

        report(99, new Test99().test());
        report(100, new Test100().test());
    }
}
