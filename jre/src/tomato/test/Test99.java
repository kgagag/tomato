package tomato.test;

public class Test99 {
    public int test() {
        String a = "特懒狗 123 哈哈 한국어";
        byte[] bytes = a.getBytes();
        for (byte b : bytes) {
            StringHelper.print20240503("" + b);
        }
        String b = new String(bytes);
        StringHelper.print20240503(b);
        return a.equals(b) ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (new Test99().test() != Result.SUCCESS) throw new AssertionError();
    }

}

