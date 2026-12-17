package tomato.test;

public class Test70 {
    public int test(){
        String str = "hello ";
        String str1 = "world";
        String str3 = str + str1;
        return "hello world".equals(str3) ? Result.SUCCESS : Result.FAILED;
    }
}
