package tomato.test;

public class Test6 {

    int a = 1;
    public void add(int i){
        if(i >= 1000){
            return;
        }
        a += i;
        add( i + 1);
    }

    public int test(){
         add(1);
        return a == 499501 ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Result.report(6, new Test6().test());
    }
}
