package java.net;

import java.io.Closeable;
import java.io.IOException;

// Tomato 的单线程 HTTP 示例使用本机回环地址，端口 0 由系统分配。
public class ServerSocket implements Closeable {
    private final int port;
    private boolean closed;

    public ServerSocket(int port) throws IOException {
        if (port < 0 || port > 65535) throw new IllegalArgumentException("Invalid port");
        this.port = bind0(port);
    }

    private native int bind0(int port) throws IOException;
    private native int accept0(Socket peer) throws IOException;
    private native void close0();

    public int getLocalPort() { return port; }
    public boolean isClosed() { return closed; }

    public Socket accept() throws IOException {
        if (closed) throw new SocketException("Socket is closed");
        Socket peer = new Socket();
        peer.connected(accept0(peer), port);
        return peer;
    }

    public void close() throws IOException {
        if (!closed) close0();
        closed = true;
    }
}
