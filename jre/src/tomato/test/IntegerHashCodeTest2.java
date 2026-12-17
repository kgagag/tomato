package tomato.test;

public class IntegerHashCodeTest2 {
    public int test(){
        Integer i = Integer.valueOf(10000);
        int hasCode = test2(i);

        if (hasCode == 10000){
            return Result.SUCCESS;
        }
        return Result.FAILED;
    }

    public int test2(Object object){
        int a  = object.hashCode();
        return a;
    }

    public static void main(String[] args) {
        Result.report("IntegerHashCodeTest2", new IntegerHashCodeTest2().test());
    }
}
