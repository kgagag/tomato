package tomato.test;

import java.net.*;

public class NetworkProbe {
    private static void emit(String key, Object value) {
        System.out.println("@@net/" + key + "=" + value);
    }

    public static void main(String[] args) throws Exception {
        InetAddress loop = InetAddress.getByName("127.0.0.1");
        emit("ipv4", loop.getHostAddress());
        emit("ipv6", InetAddress.getByName("::1").isLoopbackAddress());
        emit("wildcard", InetAddress.getByName("0.0.0.0").isAnyLocalAddress());
        emit("loop", InetAddress.getByName("localhost").isLoopbackAddress());
        emit("literal", loop.equals(InetAddress.getByAddress(new byte[]{127, 0, 0, 1})));
        emit("unresolved", InetSocketAddress.createUnresolved("example.invalid", 443).isUnresolved());
        emit("library", System.mapLibraryName("net"));
        ThreadGroup parent = Thread.currentThread().getThreadGroup();
        emit("inherited", new Thread().getThreadGroup() == parent);
        ThreadGroup group = new ThreadGroup("worker");
        Thread t = new Thread(group, null, "child", 0);
        emit("group", t.getThreadGroup() == group && group.getParent() == parent);
        t.start();
        t.join();
        emit("terminated", t.getThreadGroup() == null);
        try (Socket socket = new Socket()) {
            emit("unbound", !socket.isBound() && socket.getRemoteSocketAddress() == null);
            socket.setSoTimeout(250);
            socket.setReuseAddress(true);
            socket.setKeepAlive(true);
            socket.setTcpNoDelay(true);
            socket.setSoLinger(true, 10);
            emit("options", socket.getSoTimeout() + "/" + socket.getSoLinger() + "/"
                    + socket.getKeepAlive() + "/" + socket.getTcpNoDelay() + "/" + socket.getReuseAddress());
            try {
                socket.setSoTimeout(-1);
                throw new AssertionError();
            } catch (IllegalArgumentException expected) {
                emit("invalid", socket.getSoTimeout());
            }
            try {
                socket.shutdownOutput();
                throw new AssertionError();
            } catch (SocketException expected) {
                emit("shutdown", socket.isOutputShutdown());
            }
        }
    }
}
