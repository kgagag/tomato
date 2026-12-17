package tomato.test;

import tomato.test.leetcode.*;

import java.io.IOException;

public class Test {
    public static void main(String[] args) throws IOException, InterruptedException {
        //long t1 = System.nanoTime();
        //  两个int相加
        new Test1().test();

        // 两个 float 相加
        new Test2().test();
        //  两个高精度 double 相加
        new Test3().test();
        // for 循环
        new Test4().test();
        // while 循环
        new Test5().test();
        BranchTest.testIntLoop();
        BranchTest.testReferenceLoop();
        BranchTest.testSwitch();
        WideIncrementTest.testSignedDelta();
        WideIncrementTest.testOverflow();
        //递归修改成员变量
        new Test6().test();

        // 修改成员变量
        new Test7().test();
        OperandStackTest.testLongAssignment();
        OperandStackTest.testFieldIncrement();
        OperandStackTest.testArrayIncrement();

        // for 循环执行 100次 invokeVirtual
        new Test8().test();
        // 7层方法调用栈
        new Test9().test();

        //测试递归
        Test10.test();

        //测试 invokestatic 和 putstatic 指令
        Test11.test();

        //测试 invokevirtual

        Test12.test();

        // 测试 getfield 指令
        Test13.test();
        NullPutFieldTest.test();
        ArrayFieldNullTest.test();

        // 测试一维数组赋值读取
        new Test14().test();
        NullArrayAccessTest.test();
        ArrayBoundsTest.test();
        NegativeArraySizeTest.test();
        ArrayCopyTest.testOverlap();
        ArrayCopyTest.testNullElements();
        ArrayCopyTest.testBounds();
        ArrayCopyTest.testInvalidArrays();
        ArrayClassTest.testClassIdentity();
        ArrayClassTest.testArrayRank();
        ArrayClassTest.testCopyOf();
        ReflectArrayTest.testPrimitiveTypes();
        ReflectArrayTest.testReferenceTypes();
        ReflectArrayTest.testInvalidCreation();
        ArrayAllocationTest.testLargePrimitiveArray();
        ArrayAllocationTest.testLargeReferenceArray();
        ArrayValueTest.testFloatArray();
        ArrayValueTest.testDoubleArray();
        ArrayValueTest.testCharArray();
        ArrayValueTest.testCharField();

        //   测试多维数组赋值读取
        new Test15().test();
        MultiArrayTest.testZeroDimension();
        MultiArrayTest.testPartialAllocation();
        MultiArrayTest.testIndependentRows();

        new Test16().test();

        // 测试计算数组长度
        new Test18().test();
        // 一维数组循环赋值
        new Test19().test();
        // 多维数组循环赋值
        new Test20().test();

        // 测试 invikeinterface
        InterfaceTest interfaceTest = new Test22();
        interfaceTest.test(20240320, 5);
        new Test23().test();
        MethodDispatchTest.testInterfaceSlots();
        MethodDispatchTest.testOverloadAndOverride();
        MethodDispatchTest.testNullReceivers();
        MethodDispatchTest.testInterfaceThrow();
        MethodDispatchTest.testArrayObjectMethod();
        DefaultMethodTest.testInherited();
        DefaultMethodTest.testSpecificDefault();
        DefaultMethodTest.testClassWins();
        DefaultMethodTest.testExplicitSuper();
        InstanceOfTest.testNull();
        InstanceOfTest.testHierarchy();
        InstanceOfTest.testArrays();

        //测试数组作为参数
        new Test24().test(new int[2025], new long[5]);
        new Test25().test(new int[]{0, 2025}, new int[]{0, 0, 5});

        // 减法
        new Test26().test(Result.SUCCESS, 0);

        //测试二维数组作为参数
        new Test27().test(new int[100][100], new int[50][50]);
        new Test28().test(new int[100][100], new int[50][50]);

        new Test29().test(new int[][]{{1}}, new int[][]{{2}});

        //普通继承
        new Test31().test();
        FieldHidingTest.test();
        new FieldDescriptorTest().test();
        StaticFieldDescriptorTest.test();
        // 先实现接口后继承
        new Test33().test(20240320, 5);

        //继承抽象类
        new Test34().test(20240320, 5);

        // 力扣 第33 题
        new LeetCode_33().test();
        // 力扣 第33 题
        new Solution_63().test();
        //测试多种数据类型入参
        new Test35().test('1', 3, 4, 5.0f, 6d);

        // 力扣 第31 题
        new LeetCode_31().test();

        //创建String 对象
        new Test37().test();
        StringEncodingTest.testLiteral();
        StringEncodingTest.testRoundTrip();
        StringEncodingTest.testSlice();
        StringEncodingTest.testMalformedInput();
        StringInternTest.testLiteral();
        StringInternTest.testFirstInstance();
        StringInternTest.testUtf16Keys();
        StringInternTest.testExceptionMessage();
        new Test39().test();
        new Test42().test();
        new Test40().test();
        new Test44().test();
        new Test45().test();
        //new tomato.test.Test46().tomato.test();
        new Test47().test();

        new Test49().test();
//
        new Test50().test();
////
        new Test51().test();
////
////
        new Test52().test();
//
//
        new Test53().test();

        new Test55().test();

        new Test56().test();

        new Test57().test();

        new Test58().test();

        new Test59().test();

        new Test60().test();
        new Test61().test();
        new Test62().test();
        new Test63().test();

        new Test64().test();

        new Test65().test();

        //测试 new String
        new Test66().test();

        //测试substring
        new Test67().test();
        // 测试 String concat
        new Test69().test();

        //测试 "+" 拼接字符串
        new Test70().test();
//
//        // 测试GC
        new TestGc().test();
        new TestGC2().test();

//
//       // new tomato.test.Test71().tomato.test();
//        // 加载Throwable
//        new tomato.test.Test73().tomato.test();
//        new tomato.test.Test75().tomato.test();
//
        new Test78().test();
        new Test79().test();
        new Test106().test();
        new Test80().test();
        new Test81().test();
        //测试 String.valueOf()
        new Test82().test();
        Test83.test();
        new Test110().test();
        new Test85().test();
        new Test86().test();
        new MyHashSetTest().test();
        //测试 hashMap
        // 测试 hashSet
        new TestSet().test();
        // 测试 ArrayList
        new TestList().test();
        new TestList2().test();
        new CheckCust01().test();
        new CheckCust02().test();
        new CheckCust03().test();
        new CheckCust04().test();
        new CheckCust05().test();
        new CheckCust06().test();
        new CheckCust07().test();
        new CheckCust08().test();
        // leetcode 1
        new Solution_1().test();
        new Solution_3().test();
        new TestMap2().test();
        new Test88().test();
        new IntegerHashCodeTest().test();
        new IntegerHashCodeTest2().test();
        new TestMap3().test();
        new HashCodeTest3().test();
        new Solution_2710().test();
        new Solution_231().test();
        new Solution_14().test();
        new Solution_69().test();
        new IntTest().test();
        new Test89().test();
        new Test90().test();
        new Test91().test();
        new Test92().test();
        //new Test93().tomato.test();
        new AlphabetSwitch().test();
        new LookupSwitchExample().test();
        new Test94().test();
        new Test95().test();
        new Test97().test();
        new SimpleBasicTypeTestRunner().test();
        ComparisonMatrixTest.test();
        NumericConversionTest.testIntegerToDouble();
        NumericConversionTest.testFraction();
        NumericConversionTest.testSaturation();
        IntegerArithmeticTest.testZeroDivisor();
        IntegerArithmeticTest.testDivisionOverflow();
        IntegerArithmeticTest.testWraparound();
        IntegerArithmeticTest.testIntShifts();
        IntegerArithmeticTest.testLongShifts();
        IntegerCacheTest.test();
        FloatingPointTest.testDivision();
        FloatingPointTest.testNegation();
        FloatingPointTest.testRemainder();
        FloatingBitsTest.testFloatBits();
        FloatingBitsTest.testDoubleBits();
        //new SimpleHttpServer().tomato.test();
        new Test99().test();
        new Test100().test();
        ExceptionFlowTest.testRethrow();
        ExceptionFlowTest.testHandlerOrder();
        ExceptionFlowTest.testFinallyReturn();
        ExceptionFlowTest.testFinallyReplacesException();
        ExceptionFlowTest.testNullThrow();
        ExceptionFlowTest.testSynchronizedExit();
        ExceptionFlowTest.testNullMonitor();
        NativeCallTest.testMissingStatic();
        NativeCallTest.testMissingVirtual();
        NativeCallTest.testReservedNames();
        NativeCallTest.testNativeReturn();

        // 单线程缓存、配置文件和固定种子随机序列
        ConcurrentMapTest.test();
        PropertiesTest.test();
        RandomTest.test();
        RandomGaussianTest.test();

        // 反射访问、参数转换、方法分派和嵌套类
        FieldAccessTest.test();
        InvokeTest.test();
        NewInstanceTest.test();
        ReflectDispatchTest.test();
        ReflectFailureTest.test();
        ReflectFieldKindsTest.test();
        ReflectArrayAccessTest.test();
        ReflectNestedTest.test();

        // 异常堆栈、重抛和打印
        ImplicitTraceTest.test();
        RethrowTraceTest.test();
        PrintTraceTest.test();
        TraceOverrideTest.test();

        // 引用类型、强转和数组协变
        TypeMatrixTest.test();
        ArrayStoreTest.test();
        ArrayCopyPrefixTest.test();
        ArrayCovarianceTest.test();
        ArrayInitializationTest.test();
        PrimitiveClassTest.test();

        // 标准流与 UTF-8 输出
        StandardStreamsTest.test();
        PrintStreamTest.test();
        OutputStreamWriterTest.test();

        // Socket 生命周期，实际 TCP 收发由 LoopbackHttpTest 单独验证
        SocketTest.test();

        // 反射查询和静态初始化边界
        ReflectTest.test();
        ReflectFieldsTest.test();
        ReflectInterfacesTest.test();
        ReflectMethodsTest.test();
        ReflectConstructorTest.test();

        // 日期和时间
        DateTest.test();
        InstantTest.test();
        LocalDateTest.test();
        LocalDateTimeTest.test();
        LocalTimeTest.test();

        // UTF-8 文件读取和跨字节解码
        FileLinesTest.test();
        Utf8ReaderTest.test();

        // 文件、共享描述符和缓冲流
        FileTest.test();
        FileInputTest.test();
        FileOutputTest.test();
        FileDescriptorTest.test();
        FileBoundsTest.test();
        MissingFileTest.test();
        BufferedFileTest.test();
        BufferedReaderTest.test();
        DirectoryTest.test();
        BufferedInputTest.test();

        // 正则、格式化和系统属性
        RegexTest.test();
        MatcherTest.test();
        RegexReplaceTest.test();
        RegexSplitTest.test();
        RegexSyntaxTest.test();
        RegexBoundaryTest.test();
        FloatingTextTest.test();
        SystemPropertiesTest.test();
        FormatTest.test();
        FormatterTest.test();
        LocaleTest.test();
        ReferenceTest.test();
        FormatFlagsTest.test();
        FormatExceptionTest.test();
        RegexMatrixTest.test();

        // 对象身份、数组反射和浅拷贝
        SystemIdentityTest.test();
        ReflectArrayLengthTest.test();
        ArrayCloneTest.test();
        ObjectCloneTest.test();
        ArrayListCloneTest.test();
        HashMapCloneTest.test();

        // 字符串、包装类、小数和内存流
        StringTest.test();
        StringBuilderTest.test();
        StringBufferTest.test();
        IntegerTest.test();
        LongTest.test();
        BooleanTest.test();
        CharacterTest.test();
        MainThreadTest.test();
        NestedInitializationTest.test();
        ClassInitializationTest.testRead();
        ClassInitializationTest.testWrite();
        ClassInitializationTest.testInvoke();
        ClassInitializationTest.testForName();
        ClassInitializationTest.testOrder();
        ClassInitializationTest.testFailure();
        InvokeDynamicTest.testLambda();
        InvokeDynamicTest.testCapture();
        InvokeDynamicTest.testWide();
        InvokeDynamicTest.testBound();
        InvokeDynamicTest.testUnbound();
        InvokeDynamicTest.testBoxing();
        InvokeDynamicTest.testConstructor();
        InvokeDynamicTest.testDiscard();
        InvokeDynamicTest.testDefaultMethod();
        InvokeDynamicTest.testException();
        InvokeDynamicTest.testMarkers();
        InvokeDynamicTest.testBridges();
        InvokeDynamicTest.testCast();
        InvokeDynamicTest.testWiden();
        InvokeDynamicTest.testInitialization();
        InvokeDynamicTest.testComparator();
        InvokeDynamicTest.testGc();
        InvokeDynamicTest.testThread();
        ThreadLocalTest.test();
        ThreadLifecycleTest.test();
        ThreadInterruptTest.test();
        ThreadJoinInterruptTest.test();
        ThreadBlockedTest.test();
        ThreadWaitInterruptTest.test();
        ThreadNotifyTest.test();
        ThreadMonitorTest.test();
        ThreadExceptionTest.test();
        ThreadIsolationTest.test();
        ThreadOwnershipTest.test();
        FullGcTest.test();
        FullGcThreadTest.test();
        FullGcThreadTest.testConcurrent();
        FullGcRecoveryTest.test();

        BigDecimalTest.test();
        ByteArrayStreamTest.test();
        DataStreamTest.test();
        Base64Test.test();
        UUIDTest.test();
        StringTokenizerTest.test();

        // 大整数和浮点数学函数
        BigIntegerTest.test();
        MathTest.test();
        StrictMathTest.test();
        MathSpecialValuesTest.test();
        MathRemainderTest.test();

        // 集合、排序与常用工具类
        ArrayListTest.test();
        LinkedListTest.test();
        ArrayDequeTest.test();
        HashMapTest.test();
        LinkedHashMapTest.test();
        HashSetTest.test();
        TreeMapTest.test();
        TreeSetTest.test();
        PriorityQueueTest.test();
        CollectionsTest.test();
        ArraysTest.test();
        BitSetTest.test();
        OptionalTest.test();
        ObjectsTest.test();
        StringJoinerTest.test();
        AccessControllerTest.test();
        //long t1 = System.nanoTime();
        //new Test103().tomato.test();
        //long t2 = System.nanoTime();
        //System.out.println(System.nanoTime() - t1);
        //long t3 = t2 - t1;
        //StringHelper.print20240503(t3 + "");
        //new SimpleHttpServer().tomato.test();
    }
}
