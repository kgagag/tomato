package java.net;

import java.io.Closeable;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;

public class Socket implements Closeable {
    private volatile boolean closed;
    private boolean tcpNoDelay, keepAlive, reuseAddress;
    private int readTimeout;
    private int linger = -1;
    private volatile boolean inputShutdown, outputShutdown;
    private InetAddress remoteAddress;
    private InetAddress localAddress;
    private int remotePort;
    private int localPort = -1;
    private InputStream input;
    private OutputStream output;

    public Socket() {}

    public Socket(String host, int port) throws IOException {
        connect(new InetSocketAddress(host == null ? InetAddress.getLoopbackAddress()
                : InetAddress.getByName(host), port));
    }

    public Socket(InetAddress host, int port) throws IOException {
        if (host == null) throw new NullPointerException();
        connect(new InetSocketAddress(host, port));
    }

    public void connect(SocketAddress endpoint) throws IOException { connect(endpoint, 0); }

    public synchronized void connect(SocketAddress endpoint, int timeout) throws IOException {
        if (!(endpoint instanceof InetSocketAddress) || timeout < 0) throw new IllegalArgumentException();
        if (closed) throw new SocketException("Socket is closed");
        if (isConnected()) throw new SocketException("Already connected");
        InetSocketAddress peer = (InetSocketAddress) endpoint;
        if (peer.isUnresolved()) throw new UnknownHostException(peer.getHostString());
        InetAddress address = peer.getAddress();
        int port = peer.getPort();
        int local = connect0(address.getHostAddress(), port, timeout);
        if (closed) {
            close0();
            throw new SocketException("Socket is closed");
        }
        remoteAddress = address;
        connected(port, local);
        applyOptions();
    }

    void connected(int remote, int local) {
        remotePort = remote;
        localPort = local;
    }

    private native int connect0(String host, int port, int timeout) throws IOException;
    private native byte[] address0(boolean local);
    private native void shutdown0(boolean output) throws IOException;
    private native void configure0(int timeout, boolean noDelay, boolean keepAlive, boolean reuse, int linger)
            throws SocketException;

    // 客户端通常先配置 Socket，再建立连接。
    private void applyOptions() throws SocketException {
        checkClosed();
        if (isConnected()) configure0(readTimeout, tcpNoDelay, keepAlive, reuseAddress, linger);
    }

    public synchronized void setSoTimeout(int millis) throws SocketException {
        if (millis < 0) throw new IllegalArgumentException();
        readTimeout = millis;
        applyOptions();
    }
    public synchronized int getSoTimeout() throws SocketException { checkClosed(); return readTimeout; }
    public synchronized void setTcpNoDelay(boolean on) throws SocketException { tcpNoDelay = on; applyOptions(); }
    public synchronized boolean getTcpNoDelay() throws SocketException { checkClosed(); return tcpNoDelay; }
    public synchronized void setKeepAlive(boolean on) throws SocketException { keepAlive = on; applyOptions(); }
    public synchronized boolean getKeepAlive() throws SocketException { checkClosed(); return keepAlive; }
    public synchronized void setReuseAddress(boolean on) throws SocketException { reuseAddress = on; applyOptions(); }
    public synchronized boolean getReuseAddress() throws SocketException { checkClosed(); return reuseAddress; }

    public synchronized void setSoLinger(boolean on, int seconds) throws SocketException {
        if (on && seconds < 0) throw new IllegalArgumentException();
        linger = on ? Math.min(seconds, 65535) : -1;
        applyOptions();
    }
    public synchronized int getSoLinger() throws SocketException { checkClosed(); return linger; }

    public boolean isInputShutdown() { return inputShutdown; }
    public boolean isOutputShutdown() { return outputShutdown; }

    public synchronized void shutdownInput() throws IOException {
        checkOpen();
        if (inputShutdown) throw new SocketException("Input is already shutdown");
        shutdown0(false);
        inputShutdown = true;
    }

    public synchronized void shutdownOutput() throws IOException {
        checkOpen();
        if (outputShutdown) throw new SocketException("Output is already shutdown");
        shutdown0(true);
        outputShutdown = true;
    }

    private InetAddress address(boolean local) {
        try {
            return InetAddress.getByAddress(address0(local));
        } catch (UnknownHostException e) {
            throw new AssertionError(e);
        }
    }

    public InetAddress getInetAddress() {
        if (remoteAddress == null && isConnected()) remoteAddress = address(false);
        return remoteAddress;
    }
    public InetAddress getLocalAddress() {
        if (!isConnected() || closed) return InetAddress.anyLocalAddress();
        if (localAddress == null) localAddress = address(true);
        return localAddress;
    }
    public boolean isBound() { return isConnected(); }
    public SocketAddress getRemoteSocketAddress() {
        return isConnected() ? new InetSocketAddress(getInetAddress(), remotePort) : null;
    }
    public SocketAddress getLocalSocketAddress() {
        return isBound() ? new InetSocketAddress(getLocalAddress(), localPort) : null;
    }

    private void checkClosed() throws SocketException {
        if (closed) throw new SocketException("Socket is closed");
    }

    private native int read0(byte[] dest, int off, int len) throws IOException;
    private native void write0(byte[] src, int off, int len) throws IOException;
    private native void close0();

    public boolean isClosed() { return closed; }
    public boolean isConnected() { return localPort != -1; }
    public int getPort() { return remotePort; }
    public int getLocalPort() { return localPort; }

    private void checkOpen() throws SocketException {
        checkClosed();
        if (!isConnected()) throw new SocketException("Socket is not connected");
    }

    public InputStream getInputStream() throws IOException {
        checkOpen();
        if (inputShutdown) throw new SocketException("Input is shutdown");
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
        if (outputShutdown) throw new SocketException("Output is shutdown");
        if (output == null) output = new OutputStream() {
            private final byte[] one = new byte[1];

            public void write(int b) throws IOException {
                one[0] = (byte) b;
                write(one, 0, 1);
            }

            public void write(byte[] b, int off, int len) throws IOException {
                checkOpen();
                if (outputShutdown) throw new SocketException("Output is shutdown");
                write0(b, off, len);
            }

            public void close() throws IOException { Socket.this.close(); }
        };
        return output;
    }

    public void close() throws IOException {
        if (closed) return;
        if (isConnected()) {
            getInetAddress();
            close0();
        }
        closed = true;
    }
}
