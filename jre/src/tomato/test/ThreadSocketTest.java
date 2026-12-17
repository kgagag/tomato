package tomato.test;

import java.io.IOException;
import java.net.ServerSocket;
import java.net.Socket;

// 回环测试单独运行。无论哪一端先阻塞，另一线程都必须能继续执行字节码。
public class ThreadSocketTest {
    public static int test() throws InterruptedException, IOException {
        try (final ServerSocket server = new ServerSocket(0)) {
            final int[] received = {-1};
            Thread client = new Thread(new Runnable() {
                public void run() {
                    try (Socket socket = new Socket("127.0.0.1", server.getLocalPort())) {
                        socket.getOutputStream().write(41);
                        received[0] = socket.getInputStream().read();
                    } catch (IOException e) {
                        throw new AssertionError(e);
                    }
                }
            });
            client.start();
            try (Socket peer = server.accept()) {
                peer.getOutputStream().write(peer.getInputStream().read() + 1);
            }
            client.join();
            return received[0] == 42 ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static void main(String[] args) throws Exception {
        if (Result.report("ThreadSocketTest", test()) != Result.SUCCESS) throw new AssertionError();
    }
}
