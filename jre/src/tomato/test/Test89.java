package tomato.test;

public class Test89 {
    public int test(){
        return Long.toString(Long.MAX_VALUE).equals("9223372036854775807")
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Test89 test89 = new Test89();
        Result.report(89, test89.test());
    }
}
