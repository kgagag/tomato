package tomato.test;
import com.google.gson.stream.JsonReader;
import com.google.gson.stream.JsonWriter;
import java.io.StringReader;
import java.io.StringWriter;

public class GsonProbe {
    public static void main(String[] args) throws Exception {
        StringWriter buffer = new StringWriter();
        JsonWriter out = new JsonWriter(buffer);
        out.beginObject();
        out.name("name").value("Tomato 🍅\n\"ok\"");
        out.name("ids").beginArray().value(7L).value(-42L).endArray();
        out.name("active").value(true);
        out.name("other").nullValue();
        out.endObject();
        out.close();
        String json = buffer.toString();
        System.out.println("@@json/write=" + json);
        JsonReader in = new JsonReader(new StringReader(json));
        in.beginObject();
        if (!in.nextName().equals("name") || !in.nextString().equals("Tomato 🍅\n\"ok\"")) throw new AssertionError();
        if (!in.nextName().equals("ids")) throw new AssertionError();
        in.beginArray();
        int sum = 0;
        while (in.hasNext()) sum += in.nextInt();
        in.endArray();
        if (!in.nextName().equals("active") || !in.nextBoolean()) throw new AssertionError();
        in.nextName();
        in.nextNull();
        in.endObject();
        in.close();
        System.out.println("@@json/sum=" + sum);
    }
}
