package tomato.test;

import java.util.HashMap;

public class Test81 {
    public int test(){
        HashMap<String,String> map = new HashMap<>();
        return map.containsKey("a") ? Result.FAILED : Result.SUCCESS;
    }
}
