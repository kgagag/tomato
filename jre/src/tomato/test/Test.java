package tomato.test;

import tomato.test.leetcode.*;
import java.io.IOException;

import static tomato.test.Result.report;
import static tomato.test.Result.reportTest;

public class Test {
    public static void main(String[] args) throws IOException, InterruptedException, ReflectiveOperationException {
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
        reportTest("Branch", BranchTest.testIntLoop());
        reportTest("Branch", BranchTest.testReferenceLoop());
        reportTest("Branch", BranchTest.testSwitch());
        reportTest("WideIncrement", WideIncrementTest.testSignedDelta());
        reportTest("WideIncrement", WideIncrementTest.testOverflow());
        //递归修改成员变量
        report(6, new Test6().test());

        // 修改成员变量
        report(7, new Test7().test());
        reportTest("OperandStack", OperandStackTest.testLongAssignment());
        reportTest("OperandStack", OperandStackTest.testFieldIncrement());
        reportTest("OperandStack", OperandStackTest.testArrayIncrement());
        reportTest("OperandStack", OperandStackTest.testArrayOfArrays());
        reportTest("OperandStack", OperandStackTest.testNarrowArrayElements());
        reportTest("OperandStack", OperandStackTest.testInterfaceSlots());
        reportTest("OperandStack", OperandStackTest.testRepeatedConstants());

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
        reportTest("NullPutField", NullPutFieldTest.test());
        reportTest("ArrayFieldNull", ArrayFieldNullTest.test());

        // 测试一维数组赋值读取
        report(14, new Test14().test());
        reportTest("NullArrayAccess", NullArrayAccessTest.test());
        reportTest("ArrayBounds", ArrayBoundsTest.test());
        reportTest("NegativeArraySize", NegativeArraySizeTest.test());
        reportTest("ArrayCopy", ArrayCopyTest.testOverlap());
        reportTest("ArrayCopy", ArrayCopyTest.testNarrowPrimitives());
        reportTest("ArrayCopy", ArrayCopyTest.testWidePrimitives());
        reportTest("ArrayCopy", ArrayCopyTest.testCopyRows());
        reportTest("ArrayCopy", ArrayCopyTest.testNullElements());
        reportTest("ArrayCopy", ArrayCopyTest.testBounds());
        reportTest("ArrayCopy", ArrayCopyTest.testInvalidArrays());
        reportTest("ArrayClass", ArrayClassTest.testClassIdentity());
        reportTest("ArrayClass", ArrayClassTest.testArrayRank());
        reportTest("ArrayClass", ArrayClassTest.testCopyOf());
        reportTest("ReflectArray", ReflectArrayTest.testPrimitiveTypes());
        reportTest("ReflectArray", ReflectArrayTest.testReferenceTypes());
        reportTest("ReflectArray", ReflectArrayTest.testInvalidCreation());
        reportTest("ArrayAllocation", ArrayAllocationTest.testLargePrimitiveArray());
        reportTest("ArrayAllocation", ArrayAllocationTest.testLargeReferenceArray());
        reportTest("ArrayValue", ArrayValueTest.testFloatArray());
        reportTest("ArrayValue", ArrayValueTest.testDoubleArray());
        reportTest("ArrayValue", ArrayValueTest.testCharArray());
        reportTest("ArrayValue", ArrayValueTest.testCharField());

        //   测试多维数组赋值读取
        report(15, new Test15().test());
        reportTest("MultiArray", MultiArrayTest.testZeroDimension());
        reportTest("MultiArray", MultiArrayTest.testPartialAllocation());
        reportTest("MultiArray", MultiArrayTest.testIndependentRows());

        report(16, new Test16().test());

        // 测试计算数组长度
        report(18, new Test18().test());
        // 一维数组循环赋值
        report(19, new Test19().test());
        // 多维数组循环赋值
        report(20, new Test20().test());
        report(21, new Test21().test());

        // 测试 invikeinterface
        InterfaceTest interfaceTest = new Test22();
        report(22, interfaceTest.test(20240320, 5));
        report(23, new Test23().test());
        reportTest("MethodDispatch", MethodDispatchTest.testInterfaceSlots());
        reportTest("MethodDispatch", MethodDispatchTest.testOverloadAndOverride());
        reportTest("MethodDispatch", MethodDispatchTest.testCachedOverride());
        reportTest("MethodDispatch", MethodDispatchTest.testInterfaceCache());
        reportTest("MethodDispatch", MethodDispatchTest.testVirtualCache());
        reportTest("MethodDispatch", MethodDispatchTest.testCachedInheritedStatic());
        reportTest("MethodDispatch", MethodDispatchTest.testNullReceivers());
        reportTest("MethodDispatch", MethodDispatchTest.testInterfaceThrow());
        reportTest("MethodDispatch", MethodDispatchTest.testArrayObjectMethod());
        reportTest("MethodDispatch", MethodDispatchTest.testAcrossPackages());
        reportTest("MethodDispatch", MethodDispatchTest.testLocalOverride());
        reportTest("MethodDispatch", MethodDispatchTest.testTransitiveOverride());
        reportTest("MethodDispatch", MethodDispatchTest.testProtected());
        reportTest("MethodDispatch", MethodDispatchTest.testDefaultMethod());
        reportTest("MethodDispatch", MethodDispatchTest.testPrivateAndDefault());
        reportTest("MethodDispatch", MethodDispatchTest.testPrivate());
        reportTest("DefaultMethod", DefaultMethodTest.testInherited());
        reportTest("DefaultMethod", DefaultMethodTest.testSpecificDefault());
        reportTest("DefaultMethod", DefaultMethodTest.testClassWins());
        reportTest("DefaultMethod", DefaultMethodTest.testExplicitSuper());
        reportTest("InstanceOf", InstanceOfTest.testNull());
        reportTest("InstanceOf", InstanceOfTest.testHierarchy());
        reportTest("InstanceOf", InstanceOfTest.testSharedInterface());
        reportTest("InstanceOf", InstanceOfTest.testMixedReceivers());
        reportTest("InstanceOf", InstanceOfTest.testArrays());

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
        reportTest("FieldHiding", FieldHidingTest.test());
        reportTest("FieldHiding", FieldHidingTest.testDifferentReceivers());
        reportTest("FieldDescriptor", new FieldDescriptorTest().test());
        reportTest("StaticFieldDescriptor", StaticFieldDescriptorTest.test());
        reportTest("StaticFieldDescriptor", StaticFieldDescriptorTest.testInterface());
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
        reportTest("StringEncoding", StringEncodingTest.testLiteral());
        reportTest("StringEncoding", StringEncodingTest.testRoundTrip());
        reportTest("StringEncoding", StringEncodingTest.testSlice());
        reportTest("StringEncoding", StringEncodingTest.testMalformedInput());
        reportTest("StringIntern", StringInternTest.testLiteral());
        reportTest("StringIntern", StringInternTest.testFirstInstance());
        reportTest("StringIntern", StringInternTest.testUtf16Keys());
        reportTest("StringIntern", StringInternTest.testExceptionMessage());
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

        report(74, new Test74().test());
        report(76, new Test76().test());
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
        report("TestMap", new TestMap().test());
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
        ComparisonMatrixTest.test();
        reportTest("NumericConversion", NumericConversionTest.testIntegerToDouble());
        reportTest("NumericConversion", NumericConversionTest.testFraction());
        reportTest("NumericConversion", NumericConversionTest.testSaturation());
        reportTest("IntegerArithmetic", IntegerArithmeticTest.testZeroDivisor());
        reportTest("IntegerArithmetic", IntegerArithmeticTest.testDivisionOverflow());
        reportTest("IntegerArithmetic", IntegerArithmeticTest.testWraparound());
        reportTest("IntegerArithmetic", IntegerArithmeticTest.testIntShifts());
        reportTest("IntegerArithmetic", IntegerArithmeticTest.testLongShifts());
        reportTest("IntegerCache", IntegerCacheTest.test());
        reportTest("FloatingPoint", FloatingPointTest.testDivision());
        reportTest("FloatingPoint", FloatingPointTest.testNegation());
        reportTest("FloatingPoint", FloatingPointTest.testRemainder());
        reportTest("FloatingBits", FloatingBitsTest.testFloatBits());
        reportTest("FloatingBits", FloatingBitsTest.testDoubleBits());

        report(99, new Test99().test());
        report(100, new Test100().test());
        reportTest("ExceptionFlow", ExceptionFlowTest.testRethrow());
        reportTest("ExceptionFlow", ExceptionFlowTest.testHandlerOrder());
        reportTest("ExceptionFlow", ExceptionFlowTest.testFinallyReturn());
        reportTest("ExceptionFlow", ExceptionFlowTest.testFinallyReplacesException());
        reportTest("ExceptionFlow", ExceptionFlowTest.testNullThrow());
        reportTest("ExceptionFlow", ExceptionFlowTest.testSynchronizedExit());
        reportTest("ExceptionFlow", ExceptionFlowTest.testNullMonitor());
        reportTest("ExceptionFlow", ExceptionFlowTest.testStackOverflowRecovery());
        reportTest("ExceptionFlow", ExceptionFlowTest.testStackOverflowUnlock());
        reportTest("ExceptionFlow", ExceptionFlowTest.testStackOverflowWorker());
        reportTest("NativeCall", NativeCallTest.testMissingStatic());
        reportTest("NativeCall", NativeCallTest.testMissingVirtual());
        reportTest("NativeCall", NativeCallTest.testReservedNames());
        reportTest("NativeCall", NativeCallTest.testNativeReturn());
        reportTest("NativeCall", NativeCallTest.testMissingVirtualHandle());
        reportTest("SynchronizedNative", SynchronizedNativeTest.testInstance());
        reportTest("SynchronizedNative", SynchronizedNativeTest.testStatic());
        reportTest("SynchronizedNative", SynchronizedNativeTest.testReentrant());

        // 在标准库大型缓存建立之前运行堆压力测试。
        reportTest("InvokeDynamic", InvokeDynamicTest.testGc());
        reportTest("FullGc", FullGcTest.test());
        reportTest("FullGc", FullGcTest.testExplicit());
        reportTest("FullGc", FullGcTest.testOperand());
        reportTest("FullGc", FullGcTest.testNestedInit());
        reportTest("FullGc", FullGcTest.testDeepFrames());
        reportTest("FullGcThread", FullGcThreadTest.test());
        reportTest("FullGcThread", FullGcThreadTest.testConcurrent());
        reportTest("FullGcRecovery", FullGcRecoveryTest.test());

        // 单线程缓存、配置文件和固定种子随机序列
        reportTest("ConcurrentMap", ConcurrentMapTest.test());
        reportTest("ConcurrentMap", ConcurrentMapTest.testEntry());
        reportTest("Properties", PropertiesTest.test());
        reportTest("Random", RandomTest.test());
        reportTest("RandomGaussian", RandomGaussianTest.test());

        // 反射访问、参数转换、方法分派和嵌套类
        reportTest("FieldAccess", FieldAccessTest.test());
        reportTest("Invoke", InvokeTest.test());
        reportTest("NewInstance", NewInstanceTest.test());
        reportTest("ReflectDispatch", ReflectDispatchTest.test());
        reportTest("ReflectDispatch", ReflectDispatchTest.testRepeatedCallback());
        reportTest("ReflectFailure", ReflectFailureTest.test());
        reportTest("ReflectFieldKinds", ReflectFieldKindsTest.test());
        reportTest("ReflectArrayAccess", ReflectArrayAccessTest.test());
        reportTest("ReflectNested", ReflectNestedTest.test());

        // 异常堆栈、重抛和打印
        reportTest("ImplicitTrace", ImplicitTraceTest.test());
        reportTest("RethrowTrace", RethrowTraceTest.test());
        reportTest("PrintTrace", PrintTraceTest.test());
        reportTest("TraceOverride", TraceOverrideTest.test());

        // 引用类型、强转和数组协变
        reportTest("ArrayDescriptor", ArrayDescriptorTest.testIncompleteClass());
        reportTest("ArrayDescriptor", ArrayDescriptorTest.testInvalidNames());
        reportTest("ArrayDescriptor", ArrayDescriptorTest.testValidNames());
        reportTest("ArrayDescriptor", ArrayDescriptorTest.testRankLimit());
        reportTest("ArrayDescriptor", ArrayDescriptorTest.testDimensions());
        ReflectArrayMatrixTest.test();
        TypeMatrixTest.test();
        reportTest("ArrayStore", ArrayStoreTest.test());
        reportTest("ArrayStore", ArrayStoreTest.testComponentType());
        reportTest("ArrayCopyPrefix", ArrayCopyPrefixTest.test());
        reportTest("ArrayCovariance", ArrayCovarianceTest.test());
        reportTest("ArrayCovariance", ArrayCovarianceTest.testArrayRanks());
        reportTest("ArrayCovariance", ArrayCovarianceTest.testArrayCasts());
        reportTest("ArrayInitialization", ArrayInitializationTest.test());
        reportTest("PrimitiveClass", PrimitiveClassTest.test());

        // 标准流与 UTF-8 输出
        reportTest("StandardStreams", StandardStreamsTest.test());
        reportTest("PrintStream", PrintStreamTest.test());
        reportTest("OutputStreamWriter", OutputStreamWriterTest.test());

        // Socket 生命周期，实际 TCP 收发由 LoopbackHttpTest 单独验证
        reportTest("Socket", SocketTest.test());
        reportTest("Socket", SocketTest.testOptions());
        reportTest("Socket", SocketTest.testClosed());

        // 反射查询和静态初始化边界
        reportTest("Reflect", ReflectTest.test());
        reportTest("ReflectFields", ReflectFieldsTest.test());
        reportTest("ReflectInterfaces", ReflectInterfacesTest.test());
        reportTest("ReflectMethods", ReflectMethodsTest.test());
        reportTest("ReflectConstructor", ReflectConstructorTest.test());
        reportTest("ReflectConstructor", ReflectConstructorTest.testParameters());

        // 日期和时间
        reportTest("Date", DateTest.test());
        reportTest("Instant", InstantTest.test());
        reportTest("LocalDate", LocalDateTest.test());
        reportTest("LocalDateTime", LocalDateTimeTest.test());
        reportTest("LocalTime", LocalTimeTest.test());

        // UTF-8 文件读取和跨字节解码
        reportTest("FileLines", FileLinesTest.test());
        reportTest("Utf8Reader", Utf8ReaderTest.test());

        // 文件、共享描述符和缓冲流
        reportTest("File", FileTest.test());
        reportTest("File", FileTest.testDirectoryAccess());
        reportTest("File", FileTest.testRename());
        reportTest("File", FileTest.testRenameFailure());
        reportTest("FileInput", FileInputTest.test());
        reportTest("FileOutput", FileOutputTest.test());
        reportTest("FileDescriptor", FileDescriptorTest.test());
        reportTest("FileBounds", FileBoundsTest.test());
        reportTest("MissingFile", MissingFileTest.test());
        reportTest("BufferedFile", BufferedFileTest.test());
        reportTest("BufferedReader", BufferedReaderTest.test());
        reportTest("Directory", DirectoryTest.test());
        reportTest("BufferedInput", BufferedInputTest.test());

        // 正则、格式化和系统属性
        reportTest("Regex", RegexTest.test());
        reportTest("Matcher", MatcherTest.test());
        reportTest("RegexReplace", RegexReplaceTest.test());
        reportTest("RegexSplit", RegexSplitTest.test());
        reportTest("RegexSyntax", RegexSyntaxTest.test());
        reportTest("RegexBoundary", RegexBoundaryTest.test());
        reportTest("FloatingText", FloatingTextTest.test());
        reportTest("SystemProperties", SystemPropertiesTest.test());
        reportTest("SystemProperties", SystemPropertiesTest.testRuntime());
        reportTest("Format", FormatTest.test());
        reportTest("Formatter", FormatterTest.test());
        reportTest("Locale", LocaleTest.test());
        reportTest("Reference", ReferenceTest.test());
        reportTest("FormatFlags", FormatFlagsTest.test());
        reportTest("FormatException", FormatExceptionTest.test());
        RegexMatrixTest.test();

        // 对象身份、数组反射和浅拷贝
        reportTest("SystemIdentity", SystemIdentityTest.test());
        reportTest("ReflectArrayLength", ReflectArrayLengthTest.test());
        reportTest("ArrayClone", ArrayCloneTest.test());
        reportTest("ObjectClone", ObjectCloneTest.test());
        reportTest("ArrayListClone", ArrayListCloneTest.test());
        reportTest("HashMapClone", HashMapCloneTest.test());

        // 字符串、包装类、小数和内存流
        reportTest("String", StringTest.test());
        reportTest("StringBuilder", StringBuilderTest.test());
        reportTest("StringBuffer", StringBufferTest.test());
        reportTest("Integer", IntegerTest.test());
        reportTest("Long", LongTest.test());
        reportTest("Boolean", BooleanTest.test());
        reportTest("Character", CharacterTest.test());
        reportTest("JdkRuntime", JdkRuntimeTest.testThread());
        reportTest("JdkRuntime", JdkRuntimeTest.testMap());
        reportTest("JdkRuntime", JdkRuntimeTest.testRandom());
        reportTest("JdkRuntime", JdkRuntimeTest.testEncoding());
        reportTest("JdkRuntime", JdkRuntimeTest.testArray());
        reportTest("JdkRuntime", JdkRuntimeTest.testConstructor());
        reportTest("MainThread", MainThreadTest.test());
        reportTest("NestedInitialization", NestedInitializationTest.test());
        reportTest("ClassInitialization", ClassInitializationTest.testRead());
        reportTest("ClassInitialization", ClassInitializationTest.testWrite());
        reportTest("ClassInitialization", ClassInitializationTest.testInvoke());
        reportTest("ClassInitialization", ClassInitializationTest.testLoadClass());
        reportTest("ClassInitialization", ClassInitializationTest.testForName());
        reportTest("ClassInitialization", ClassInitializationTest.testOrder());
        reportTest("ClassInitialization", ClassInitializationTest.testFailure());
        reportTest("ClassInitialization", ClassInitializationTest.testCachedStatic());
        reportTest("ClassInitialization", ClassInitializationTest.testCachedFailure());
        reportTest("InvokeDynamic", InvokeDynamicTest.testLambda());
        reportTest("InvokeDynamic", InvokeDynamicTest.testOverloadedSites());
        reportTest("InvokeDynamic", InvokeDynamicTest.testCapture());
        reportTest("InvokeDynamic", InvokeDynamicTest.testWide());
        reportTest("InvokeDynamic", InvokeDynamicTest.testBound());
        reportTest("InvokeDynamic", InvokeDynamicTest.testUnbound());
        reportTest("InvokeDynamic", InvokeDynamicTest.testBoxing());
        reportTest("InvokeDynamic", InvokeDynamicTest.testConstructor());
        reportTest("InvokeDynamic", InvokeDynamicTest.testDiscard());
        reportTest("InvokeDynamic", InvokeDynamicTest.testDefaultMethod());
        reportTest("InvokeDynamic", InvokeDynamicTest.testException());
        reportTest("InvokeDynamic", InvokeDynamicTest.testMarkers());
        reportTest("InvokeDynamic", InvokeDynamicTest.testBridges());
        reportTest("InvokeDynamic", InvokeDynamicTest.testCast());
        reportTest("InvokeDynamic", InvokeDynamicTest.testWiden());
        reportTest("InvokeDynamic", InvokeDynamicTest.testInitialization());
        reportTest("InvokeDynamic", InvokeDynamicTest.testComparator());
        reportTest("InvokeDynamic", InvokeDynamicTest.testThread());
        reportTest("ThreadLocal", ThreadLocalTest.test());
        reportTest("ThreadLifecycle", ThreadLifecycleTest.test());
        reportTest("ThreadInterrupt", ThreadInterruptTest.test());
        reportTest("ThreadPark", ThreadParkTest.testPermit());
        reportTest("ThreadPark", ThreadParkTest.testInterrupt());
        reportTest("ThreadPark", ThreadParkTest.testTimeout());
        reportTest("ThreadPark", ThreadParkTest.testLock());
        reportTest("ThreadPark", ThreadParkTest.testExecutor());
        reportTest("ThreadJoinInterrupt", ThreadJoinInterruptTest.test());
        reportTest("ThreadBlocked", ThreadBlockedTest.test());
        reportTest("ThreadBlocked", ThreadBlockedTest.testWaitReleasesContendedLock());
        reportTest("ThreadWaitInterrupt", ThreadWaitInterruptTest.test());
        reportTest("ThreadNotify", ThreadNotifyTest.test());
        reportTest("ThreadMonitor", ThreadMonitorTest.test());
        reportTest("ThreadException", ThreadExceptionTest.test());
        reportTest("ThreadIsolation", ThreadIsolationTest.test());
        reportTest("ThreadOwnership", ThreadOwnershipTest.test());

        reportTest("BigDecimal", BigDecimalTest.test());
        reportTest("ByteArrayStream", ByteArrayStreamTest.test());
        reportTest("DataStream", DataStreamTest.test());
        reportTest("ObjectStream", ObjectStreamTest.testConstructor());
        reportTest("ObjectStream", ObjectStreamTest.testReferences());
        reportTest("ObjectStream", ObjectStreamTest.testCollections());
        reportTest("ObjectStream", ObjectStreamTest.testReset());
        reportTest("ObjectStream", ObjectStreamTest.testInvalidHeader());
        reportTest("Base64", Base64Test.test());
        reportTest("UUID", UUIDTest.test());
        reportTest("StringTokenizer", StringTokenizerTest.test());

        // 大整数和浮点数学函数
        reportTest("BigInteger", BigIntegerTest.test());
        reportTest("Math", MathTest.test());
        reportTest("StrictMath", StrictMathTest.test());
        reportTest("MathSpecialValues", MathSpecialValuesTest.test());
        reportTest("MathRemainder", MathRemainderTest.test());

        // 集合、排序与常用工具类
        reportTest("ArrayList", ArrayListTest.test());
        reportTest("LinkedList", LinkedListTest.test());
        reportTest("ArrayDeque", ArrayDequeTest.test());
        reportTest("HashMap", HashMapTest.test());
        reportTest("LinkedHashMap", LinkedHashMapTest.test());
        reportTest("HashSet", HashSetTest.test());
        reportTest("TreeMap", TreeMapTest.test());
        reportTest("TreeSet", TreeSetTest.test());
        reportTest("PriorityQueue", PriorityQueueTest.test());
        reportTest("Collections", CollectionsTest.test());
        reportTest("Arrays", ArraysTest.test());
        reportTest("BitSet", BitSetTest.test());
        reportTest("Optional", OptionalTest.test());
        reportTest("Objects", ObjectsTest.test());
        reportTest("StringJoiner", StringJoinerTest.test());
        reportTest("AccessController", AccessControllerTest.test());
    }
}
