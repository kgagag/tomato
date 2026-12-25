import java.util.LinkedHashMap;
import java.util.Map;
import com.alibaba.fastjson2.JSON;

public class FastjsonProbe {
    public static void main(String[] args) {
        Map<String, Object> result = new LinkedHashMap<>();
        result.put("code", 0);
        result.put("msg", "操作成功");
        System.out.println(JSON.toJSONString(result));
    }
}
