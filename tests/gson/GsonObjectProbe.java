package tomato.test;

import com.google.gson.Gson;
import com.google.gson.JsonSyntaxException;

public class GsonObjectProbe {
    public static class User {
        private int id;
        private String name;
        private boolean active;
        private int[] scores;
        private Address address;
        private transient String token = "private";
        private String kind = "user";
    }

    public static class Address {
        private String city;
    }

    public static void main(String[] args) {
        Gson gson = new Gson();
        String json = "{\"id\":42,\"name\":\"Tomato 🍅\",\"active\":true,\"scores\":[1,3,5],"
                + "\"address\":{\"city\":\"上海\"},\"unknown\":7}";
        User user = gson.fromJson(json, User.class);
        if (user.id != 42 || !user.active || user.scores[1] != 3
                || !"上海".equals(user.address.city) || !"user".equals(user.kind)) throw new AssertionError();
        String encoded = gson.toJson(user);
        if (encoded.contains("token") || encoded.contains("unknown")) throw new AssertionError();
        System.out.println("@@json/object=" + encoded);
        User copy = gson.fromJson(encoded, User.class);
        System.out.println("@@json/roundtrip=" + copy.name + "/" + copy.address.city + "/" + copy.scores[2]);
        try {
            gson.fromJson("{\"id\":\"oops\"}", User.class);
            throw new AssertionError();
        } catch (JsonSyntaxException expected) {
            System.out.println("@@json/invalid=" + expected.getClass().getSimpleName());
        }
    }
}
