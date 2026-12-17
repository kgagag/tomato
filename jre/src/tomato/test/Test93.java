package tomato.test;

public class Test93 {
    public int test(){
        String str = "hello world";
        str = str.replaceAll("hello","ni hao");
        if(str.equals("ni hao world")){
            return Result.SUCCESS;
        }
        return Result.FAILED;
    }

    public static void main(String[] args) {
        Result.report(93, new Test93().test());
    }
}
