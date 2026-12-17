package tomato.test;

public class Test91 {
    public int test(){
        Long value = Long.valueOf(10000L);
        Long l = new Long(10000L);
        return value.equals(l) && value != l ? Result.SUCCESS : Result.FAILED;
    }
}
