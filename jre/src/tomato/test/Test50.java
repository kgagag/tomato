package tomato.test;

public class Test50 {
    public int test(){
        char[] c = new char[]{'h','e','l','l','o'};
        String s = new String(c,0,2);
        return "he".equals(s) ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Test50 test50 = new Test50();
        Result.report(50, test50.test());
    }
}
