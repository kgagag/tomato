package tomato.test;

import java.net.Socket;
import java.net.SocketException;
import java.io.IOException;

public class SocketTest {
    public static int test() {
        try {
            Socket socket = new Socket();
            if (socket.isConnected() || socket.isClosed() || socket.getLocalPort() != -1) {
                return Result.FAILED;
            }
            try {
                socket.getOutputStream();
                return Result.FAILED;
            } catch (SocketException expected) {
                socket.close();
                socket.close();
                return socket.isClosed() && !socket.isConnected() ? Result.SUCCESS : Result.FAILED;
            }
        } catch (IOException unexpected) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
