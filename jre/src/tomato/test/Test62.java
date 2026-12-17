package tomato.test;

public class Test62 {
    public int test(){
      int i =   Float.floatToRawIntBits(123.01f);
        return 1123419423 == i ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Result.report(62, new Test62().test());
    }
}
