package tomato.test;

public class Test67 {
    public int test(){
        String a = "hello world";
        String b = a.substring(0,4);
        return "hell".equals(b) ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Test67 test67 = new Test67();
        Result.report(67, test67.test());
    }
}
