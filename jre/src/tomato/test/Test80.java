package tomato.test;

public class Test80 {
    public int test(){
        Test80 test80 = new Test80();
        return Test80.class.getName().equals(test80.getClass().getName()) ? Result.SUCCESS : Result.FAILED;
    }
}
