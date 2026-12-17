package tomato.test;

public class Test100 {
    public int test(){
        long start = System.nanoTime();
        long now = System.currentTimeMillis();
        return now > 0 && System.nanoTime() - start >= 0 ? Result.SUCCESS : Result.FAILED;
    }
}
