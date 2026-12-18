package tomato.test;

import com.alibaba.fastjson2.JSON;
import com.fasterxml.jackson.core.JsonFactory;
import com.fasterxml.jackson.core.JsonParser;
import com.fasterxml.jackson.core.JsonToken;
import com.fasterxml.jackson.databind.ObjectMapper;
import com.google.gson.Gson;
import cn.hutool.json.JSONUtil;

public class JsonChecks {
    public static class User {
        public int id;
        public String name;
        public int[] scores;
    }

    private static final String INPUT = "{\"id\":7,\"name\":\"番茄\\nJava\",\"scores\":[3,5]}";

    static void check(User user) {
        if (user.id != 7 || !"番茄\nJava".equals(user.name)
                || user.scores.length != 2 || user.scores[0] != 3 || user.scores[1] != 5)
            throw new AssertionError("JSON round trip");
        System.out.println(user.id + "/" + user.name.replace('\n', '-') + "/" + user.scores[1]);
    }

    public static class GsonJson {
        public static void main(String[] args) {
            Gson gson = new Gson();
            User user = gson.fromJson(INPUT, User.class);
            check(gson.fromJson(gson.toJson(user), User.class));
        }
    }

    public static class Jackson {
        public static void main(String[] args) throws Exception {
            ObjectMapper mapper = new ObjectMapper();
            User user = mapper.readValue(INPUT, User.class);
            check(mapper.readValue(mapper.writeValueAsString(user), User.class));
        }
    }

    public static class JacksonStream {
        public static void main(String[] args) throws Exception {
            try (JsonParser parser = new JsonFactory().createParser(INPUT)) {
                int sum = 0;
                while (parser.nextToken() != null) {
                    if (parser.currentToken() == JsonToken.VALUE_NUMBER_INT) sum += parser.getIntValue();
                }
                if (sum != 15) throw new AssertionError(sum);
                System.out.println(sum);
            }
        }
    }

    public static class Fastjson2 {
        public static void main(String[] args) {
            User user = JSON.parseObject(INPUT, User.class);
            check(JSON.parseObject(JSON.toJSONString(user), User.class));
        }
    }

    public static class HutoolJson {
        public static void main(String[] args) {
            User user = JSONUtil.toBean(INPUT, User.class);
            check(JSONUtil.toBean(JSONUtil.toJsonStr(user), User.class));
        }
    }
}
