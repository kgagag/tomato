package tomato.test;

public class IntegerHashCodeTest {
    public int test(){
        Integer a = Integer.valueOf(1000);
        Integer b = 1000;
        if(a.intValue() == b.intValue()){
            return Result.SUCCESS;
        }
        return Result.FAILED;
    }

    public static void main(String[] args) {
        IntegerHashCodeTest hashCodeTest = new IntegerHashCodeTest();
        Result.report("IntegerHashCodeTest", hashCodeTest.test());
    }
}
