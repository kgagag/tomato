package tomato.test;

public class Test52 {
    public int test(){
        char[] c = new char[]{'h','e','l','l','o'};
        char[] chars = new char[5];
        System.arraycopy(c, 0, chars, 0,
                Math.min(2, 4));
        return chars[0] == 'h' && chars[1] == 'e' && chars[2] == 0 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Result.report(52, new Test52().test());
    }
}
