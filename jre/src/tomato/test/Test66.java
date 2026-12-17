package tomato.test;

public class Test66{
    public int test(){
        String a = "hello world";
        String b = new String(a);
        return a != b && a.equals(b) ? Result.SUCCESS : Result.FAILED;
    }
}
