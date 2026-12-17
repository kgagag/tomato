package tomato.test;

public class Test75 {
    public int test(){
        Throwable e = new RuntimeException("exception");
        return "exception".equals(e.getMessage()) ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Test75 test73 = new Test75();
        Result.report(75, test73.test());
    }
}
