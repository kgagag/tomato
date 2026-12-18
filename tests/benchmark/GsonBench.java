import com.google.gson.JsonParser;

public class GsonBench {
    public static void main(String[] args) {
        Compare.main(args);
        if (args.length == 0) return;
        String json = "{\"id\":42,\"name\":\"Tomato\",\"scores\":[1,3,5],\"active\":true}";
        Compare.measure("gson", () -> {
            int sum = 0;
            for (int i = 0; i < 20; i++) {
                sum += JsonParser.parseString(json).getAsJsonObject().get("id").getAsInt();
            }
            return sum;
        });
    }
}
