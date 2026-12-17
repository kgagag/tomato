package tomato.test;

public class HashCodeTest3 {
    public int test(){
        String[][] srr = new String[10][10];
        int hascode = srr.hashCode();
        return hascode == test2(srr) ? Result.SUCCESS : Result.FAILED;
    }

    public int test2(Object object){
        return object.hashCode();
    }
}
