package java.net;

import java.io.Closeable;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;

public class Socket implements Closeable {
    private boolean closed;
    private int remotePort;
    private int localPort = -1;
    private InputStream input;
    private OutputStream output;

    public Socket() {}

    public Socket(String host, int port) throws IOException {
        if (port < 0 || port > 65535) throw new IllegalArgumentException("Invalid port");
        connected(port, connect0(host == null ? "127.0.0.1" : host, port));
    }

    void connected(int remote, int local) {
        remotePort = remote;
        localPort = local;
    }

    private native int connect0(String host, int port) throws IOException;
    private native int read0(byte[] dest, int off, int len) throws IOException;
    private native void write0(byte[] src, int off, int len) throws IOException;
    private native void close0();

    public boolean isClosed() { return closed; }
    public boolean isConnected() { return localPort != -1; }
    public int getPort() { return remotePort; }
    public int getLocalPort() { return localPort; }

    private void checkOpen() throws SocketException {
        if (closed) throw new SocketException("Socket is closed");
        if (!isConnected()) throw new SocketException("Socket is not connected");
    }

    public InputStream getInputStream() throws IOException {
        checkOpen();
        if (input == null) input = new InputStream() {
            private final byte[] one = new byte[1];

            public int read() throws IOException {
                return read(one, 0, 1) < 0 ? -1 : one[0] & 255;
            }

            public int read(byte[] b, int off, int len) throws IOException {
                checkOpen();
                return read0(b, off, len);
            }

            public void close() throws IOException { Socket.this.close(); }
        };
        return input;
    }

    public OutputStream getOutputStream() throws IOException {
        checkOpen();
        if (output == null) output = new OutputStream() {
            private final byte[] one = new byte[1];

            public void write(int b) throws IOException {
                one[0] = (byte) b;
                write(one, 0, 1);
            }

            public void write(byte[] b, int off, int len) throws IOException {
                checkOpen();
                write0(b, off, len);
            }

            public void close() throws IOException { Socket.this.close(); }
        };
        return output;
    }

    public void close() throws IOException {
        if (!closed && isConnected()) close0();
        closed = true;
    }
}
