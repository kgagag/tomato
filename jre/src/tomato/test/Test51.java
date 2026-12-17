package tomato.test;

public class Test51 {
    public int test(){
        char[] c = new char[]{'h','e','l','l','o'};
        String s = new String(c);
        return "hello".equals(s) ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Result.report(51, new Test51().test());
    }
}
