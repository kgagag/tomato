package tomato.test;

public class Test82 {
    public int test(){
        return "12345".equals(String.valueOf(12345)) ? Result.SUCCESS : Result.FAILED;
    }
}
