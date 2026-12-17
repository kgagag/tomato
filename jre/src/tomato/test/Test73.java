package tomato.test;

public class Test73 {
    public int test(){
        Throwable e = new Throwable("exception");
        return "exception".equals(e.getMessage()) ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Test73 test73 = new Test73();
        Result.report(73, test73.test());
    }
}
