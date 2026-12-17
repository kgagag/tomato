package tomato.test;

import java.util.ArrayList;
import java.util.List;

public class TestList {
    public int test(){
        List<String> stringList = new ArrayList<>();
        for(int i = 0 ; i < 10; i ++) {
            stringList.add("测试list" + i);
        }
        if (stringList.size() != 10) return Result.FAILED;
        for (int i = 0; i < stringList.size(); i++) {
            if (!("测试list" + i).equals(stringList.get(i))) return Result.FAILED;
        }
        return Result.SUCCESS;
    }

    public static void main(String[] args) {
        Result.check("TestList", new TestList().test());
    }
}
