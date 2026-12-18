package tomato.test;

import java.io.*;
import java.net.Socket;
import cn.hutool.http.HttpUtil;
import okhttp3.*;
import okio.*;
import org.apache.http.client.methods.*;
import org.apache.http.impl.client.*;
import org.apache.http.impl.io.DefaultHttpResponseParser;
import org.apache.http.impl.io.HttpTransportMetricsImpl;
import org.apache.http.impl.io.SessionInputBufferImpl;
import org.apache.http.util.EntityUtils;

public class NetChecks {
    static int port() throws IOException {
        try (DataInputStream in = new DataInputStream(new FileInputStream("port.bin"))) {
            return in.readUnsignedShort();
        }
    }

    static String url() throws IOException { return "http://127.0.0.1:" + port() + "/tomato"; }

    static void check(String body) {
        if (!"番茄 HTTP".equals(body)) throw new AssertionError(body);
        System.out.println(body);
    }

    public static class ApacheHttp {
        public static void main(String[] args) throws Exception {
            try (CloseableHttpClient client = HttpClients.createDefault();
                 CloseableHttpResponse response = client.execute(new HttpGet(url()))) {
                check(EntityUtils.toString(response.getEntity(), "UTF-8"));
            }
        }
    }

    public static class HttpCore {
        public static void main(String[] args) throws Exception {
            try (Socket socket = new Socket("127.0.0.1", port())) {
                String request = "GET /tomato HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n";
                socket.getOutputStream().write(request.getBytes("US-ASCII"));
                SessionInputBufferImpl in = new SessionInputBufferImpl(new HttpTransportMetricsImpl(), 1024);
                in.bind(socket.getInputStream());
                org.apache.http.HttpResponse response = new DefaultHttpResponseParser(in).parse();
                if (response.getStatusLine().getStatusCode() != 200) throw new AssertionError("status");
                byte[] bytes = new byte[Integer.parseInt(response.getFirstHeader("Content-Length").getValue())];
                for (int offset = 0; offset < bytes.length;) {
                    int n = in.read(bytes, offset, bytes.length - offset);
                    if (n <= 0) throw new EOFException();
                    offset += n;
                }
                check(new String(bytes, "UTF-8"));
            }
        }
    }

    public static class OkHttp {
        public static void main(String[] args) throws Exception {
            OkHttpClient client = new OkHttpClient();
            Request request = new Request.Builder().url(url()).build();
            try (Response response = client.newCall(request).execute()) {
                check(response.body().string());
            }
        }
    }

    public static class HutoolHttp {
        public static void main(String[] args) throws Exception {
            check(HttpUtil.get(url()));
        }
    }

    public static class OkioHttp {
        public static void main(String[] args) throws Exception {
            try (Socket socket = new Socket("127.0.0.1", port())) {
                BufferedSink out = Okio.buffer(Okio.sink(socket.getOutputStream()));
                out.writeUtf8("GET /tomato HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n");
                out.flush();
                BufferedSource in = Okio.buffer(Okio.source(socket.getInputStream()));
                while (!in.readUtf8LineStrict().isEmpty()) {}
                check(in.readUtf8());
            }
        }
    }
}
