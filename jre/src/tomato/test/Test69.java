package tomato.test;

public class Test69 {
    public int test(){
        String str = "hello";
        String str2 = str.concat(" 测试 concat");
        return "hello 测试 concat".equals(str2) ? Result.SUCCESS : Result.FAILED;
    }
}
