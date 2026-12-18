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

    public static int testOptions() throws IOException {
        try (Socket socket = new Socket()) {
            socket.setKeepAlive(true);
            socket.setTcpNoDelay(true);
            socket.setSoTimeout(250);
            socket.setSoLinger(true, 10);
            socket.setSoLinger(false, 0);
            try {
                socket.setSoTimeout(-1);
                return Result.FAILED;
            } catch (IllegalArgumentException expected) {
                return socket.getKeepAlive() && socket.getTcpNoDelay()
                        && socket.getSoTimeout() == 250 && socket.getSoLinger() == -1
                        ? Result.SUCCESS : Result.FAILED;
            }
        }
    }

    public static int testClosed() throws IOException {
        Socket socket = new Socket();
        socket.close();
        try {
            socket.getSoTimeout();
            return Result.FAILED;
        } catch (SocketException expected) {
            return !socket.isBound() && socket.getRemoteSocketAddress() == null
                    ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static void main(String[] args) throws IOException {
        Result.check("SocketTest", test());
        Result.check("SocketTest", testOptions(), "testOptions");
        Result.check("SocketTest", testClosed(), "testClosed");
    }
}
