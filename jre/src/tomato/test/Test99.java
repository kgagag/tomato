package tomato.test;

public class Test99 {
    public int test() {
        String a = "特懒狗 123 哈哈 한국어";
        byte[] bytes = a.getBytes();
        String b = new String(bytes);
        return a.equals(b) ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (Result.report("Test99", new Test99().test()) != Result.SUCCESS) throw new AssertionError();
    }

}

