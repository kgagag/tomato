package tomato.test;

import java.io.InputStream;
import java.net.*;

// 在同一个线程内建立回环连接，不依赖外部服务器或固定端口。
public class SocketLifecycleTest {
    public static int test() throws Exception {
        try (ServerSocket server = new ServerSocket(0); Socket client = new Socket()) {
            client.setSoTimeout(100);
            client.setTcpNoDelay(true);
            client.setKeepAlive(true);
            client.connect(new InetSocketAddress("127.0.0.1", server.getLocalPort()), 3000);
            try (Socket peer = server.accept()) {
                if (!client.getRemoteSocketAddress().equals(peer.getLocalSocketAddress())
                        || !peer.getRemoteSocketAddress().equals(client.getLocalSocketAddress()))
                    return Result.FAILED;
                InputStream in = client.getInputStream();
                try {
                    in.read();
                    return Result.FAILED;
                } catch (SocketTimeoutException expected) {
                    client.setSoTimeout(3000);
                }
                peer.setSoTimeout(3000);
                client.getOutputStream().write(41);
                client.shutdownOutput();
                if (!client.isOutputShutdown() || peer.getInputStream().read() != 41
                        || peer.getInputStream().read() != -1) return Result.FAILED;
                peer.getOutputStream().write(42);
                if (in.read() != 42) return Result.FAILED;
                client.shutdownInput();
                return client.isInputShutdown() ? Result.SUCCESS : Result.FAILED;
            }
        }
    }

    public static void main(String[] args) throws Exception {
        Result.check("SocketLifecycleTest", test());
    }
}
