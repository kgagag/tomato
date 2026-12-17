package tomato.test;

public class SimpleBasicTypeTestRunner {
    public void test() {
        TestPrimitives test = new TestPrimitives();
        Result.report("TestPrimitives", test.testBoolean());
        Result.report("TestPrimitives", test.testBooleanFalse());
        Result.report("TestPrimitives", test.testByte());
        Result.report("TestPrimitives", test.testByteMin());
        Result.report("TestPrimitives", test.testShort());
        Result.report("TestPrimitives", test.testShortNegative());
        Result.report("TestPrimitives", test.testInteger());
        Result.report("TestPrimitives", test.testIntegerMin());
        Result.report("TestPrimitives", test.testLong());
        Result.report("TestPrimitives", test.testLongNegative());
        Result.report("TestPrimitives", test.testFloat());
        Result.report("TestPrimitives", test.testFloatNaN());
        Result.report("TestPrimitives", test.testFloatInfinity());
        Result.report("TestPrimitives", test.testDoublePrecision());
        Result.report("TestPrimitives", test.testFloatPrecision());
        Result.report("TestPrimitives", test.testIntegerCache());
        Result.report("TestPrimitives", test.testIntegerNoCache());
        Result.report("TestPrimitives", test.testIntArithmetic());
        Result.report("TestPrimitives", test.testLongArithmetic());
        Result.report("TestPrimitives", test.testWideningConversion());
        Result.report("TestPrimitives", test.testNarrowingConversion());
        Result.report("TestPrimitives", test.testByteOverflow());
        Result.report("TestPrimitives", test.testShortOverflow());
        Result.report("TestPrimitives", test.testFloatComparison());
        Result.report("TestPrimitives", test.testDoubleComparison());
        Result.report("TestPrimitives", test.testDoubleZero());
        Result.report("TestPrimitives", test.testFloatZero());
        Result.report("TestPrimitives", test.testParseInt());
        Result.report("TestPrimitives", test.testMixedArithmetic());
        Result.report("TestPrimitives", test.testDoubleValueOf());
    }

    public static void main(String[] args) {
        new SimpleBasicTypeTestRunner().test();
    }
}
