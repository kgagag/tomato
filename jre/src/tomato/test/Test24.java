package tomato.test;

public class Test24 {
    public int test(int[] irr, long[] lrr){
        return irr.length + lrr.length;
    }

    public static void main(String[] args) {
        Result.report(24, new Test24().test(new int[2025], new long[5]) == 2030
                ? Result.SUCCESS : Result.FAILED);
    }
}
