package tomato.test;

public class Test53 {
    public int test(){

      return  Math.min(1,2);

    }

    public static void main(String[] args) {
        Result.report(53, new Test53().test() == 1 ? Result.SUCCESS : Result.FAILED);
    }
}
