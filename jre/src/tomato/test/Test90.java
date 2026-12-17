package tomato.test;

public class Test90 {
    public int test(){
        long a =  sub(Long.MAX_VALUE,Long.MAX_VALUE - 1000);
        return a == 1000 ? Result.SUCCESS : Result.FAILED;
    }

    public long sub(long l1 ,long l2){
        return l1 - l2;
    }
}
