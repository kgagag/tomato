package tomato.test;

import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.io.IOException;
import java.net.ServerSocket;
import java.net.Socket;

public class LoopbackHttpTest {
    public static int test() {
        try (ServerSocket server = new ServerSocket(0);
             Socket client = new Socket("127.0.0.1", server.getLocalPort());
             Socket peer = server.accept()) {
            if (client.getPort() != peer.getLocalPort() || client.getLocalPort() != peer.getPort()) {
                return Result.FAILED;
            }
            client.getOutputStream().write("GET / HTTP/1.0\r\n\r\n".getBytes("UTF-8"));
            BufferedReader request = new BufferedReader(new InputStreamReader(peer.getInputStream(), "UTF-8"));
            if (!"GET / HTTP/1.0".equals(request.readLine()) || !"".equals(request.readLine())) {
                return Result.FAILED;
            }
            peer.getOutputStream().write("HTTP/1.0 200 OK\r\nContent-Length: 3\r\n\r\n中".getBytes("UTF-8"));
            peer.close();
            BufferedReader response = new BufferedReader(new InputStreamReader(client.getInputStream(), "UTF-8"));
            return "HTTP/1.0 200 OK".equals(response.readLine()) && "Content-Length: 3".equals(response.readLine())
                    && "".equals(response.readLine()) && "中".equals(response.readLine()) && response.read() == -1
                    ? Result.SUCCESS : Result.FAILED;
        } catch (IOException unexpected) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (Result.report("LoopbackHttpTest", test()) != Result.SUCCESS) throw new AssertionError();
    }
}
