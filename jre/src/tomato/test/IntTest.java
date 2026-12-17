package tomato.test;

public class IntTest {
    public int test(){
        int i = 1000363634;
        return i * i == -1213150524 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Result.report("IntTest", new IntTest().test());
    }
}
