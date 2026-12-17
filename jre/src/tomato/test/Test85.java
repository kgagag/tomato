package tomato.test;

public class Test85 {
    public Integer test(){
        int[][] ints = new int[1][1];
        String name = ints.getClass().getName();
        return "[[I".equals(name) ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Result.report(85, new Test85().test());
    }
}
