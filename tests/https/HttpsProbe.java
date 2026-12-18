import java.io.File;
import java.io.InputStream;
import java.net.URL;
import javax.net.ssl.HttpsURLConnection;
import javax.net.ssl.SSLHandshakeException;

public class HttpsProbe {
    public static void main(String[] args) throws Exception {
        boolean trusted = args[1].equals("trusted");
        if (trusted) {
            System.setProperty("javax.net.ssl.trustStore", new File("trust.jks").getAbsolutePath());
            System.setProperty("javax.net.ssl.trustStoreType", "JKS");
            System.setProperty("javax.net.ssl.trustStorePassword", "changeit");
        }
        HttpsURLConnection connection = (HttpsURLConnection) new URL(args[0]).openConnection();
        connection.setReadTimeout(10000);
        try (InputStream in = connection.getInputStream()) {
            if (!trusted) throw new AssertionError("Untrusted certificate accepted");
            if (connection.getResponseCode() != 200 || in.read() != 65 || in.read() != -1)
                throw new AssertionError("Unexpected HTTP response");
            System.out.println("trusted 200 A " + connection.getCipherSuite());
        } catch (SSLHandshakeException ex) {
            if (trusted || !ex.getMessage().contains("PKIX")) throw ex;
            System.out.println("untrusted rejected");
        } finally {
            connection.disconnect();
        }
    }
}
