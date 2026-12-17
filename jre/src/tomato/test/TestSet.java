package tomato.test;

import java.util.HashSet;
import java.util.Set;

public class TestSet {
    public int test(){
        Set<String> set = new HashSet<>();
        set.add("aaa");
        set.add("aaa");
        set.add("aaa");
        set.add("aaa");
        set.add("aaa");

        if(set.size() == 1 && set.contains("aaa")){
            return Result.SUCCESS;
        }else {
            return Result.FAILED;
        }
    }
}
