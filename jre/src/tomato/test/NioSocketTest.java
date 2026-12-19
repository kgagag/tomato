package tomato.test;

import java.net.InetSocketAddress;
import java.net.Socket;
import java.net.StandardSocketOptions;
import java.nio.ByteBuffer;
import java.nio.channels.SelectionKey;
import java.nio.channels.Selector;
import java.nio.channels.ServerSocketChannel;
import java.nio.channels.SocketChannel;

public class NioSocketTest {
    private static void check(boolean ok, String step) {
        if (!ok) throw new AssertionError(step);
    }

    public static void main(String[] args) throws Exception {
        try (ServerSocketChannel server = ServerSocketChannel.open();
             Selector selector = Selector.open();
             Socket client = new Socket()) {
            server.setOption(StandardSocketOptions.SO_REUSEADDR, true);
            server.bind(new InetSocketAddress("127.0.0.1", 0));
            server.configureBlocking(false);
            check(server.getOption(StandardSocketOptions.SO_REUSEADDR), "reuse address");
            check(server.accept() == null, "nonblocking accept");
            SelectionKey listener = server.register(selector, SelectionKey.OP_ACCEPT);
            selector.wakeup();
            check(selector.select() == 0, "wakeup");

            client.connect(server.getLocalAddress(), 3000);
            client.setSoTimeout(3000);
            check(selector.select(3000) == 1 && listener.isAcceptable(), "accept event");
            selector.selectedKeys().clear();
            try (SocketChannel peer = server.accept()) {
                check(peer.getRemoteAddress().equals(client.getLocalSocketAddress()), "peer");
                peer.configureBlocking(false);
                SelectionKey key = peer.register(selector, SelectionKey.OP_READ);
                ByteBuffer data = ByteBuffer.allocateDirect(8);
                check(peer.read(data) == 0, "nonblocking read");
                client.getOutputStream().write(42);
                check(selector.select(3000) == 1 && key.isReadable(), "read event");
                selector.selectedKeys().clear();
                check(peer.read(data) == 1 && data.get(0) == 42, "read");
                data.flip();
                key.interestOps(SelectionKey.OP_WRITE);
                check(selector.select(3000) == 1 && key.isWritable(), "write event");
                selector.selectedKeys().clear();
                check(peer.write(data) == 1 && client.getInputStream().read() == 42, "reply");
                key.interestOps(SelectionKey.OP_READ);
                client.shutdownOutput();
                data.clear();
                check(selector.select(3000) == 1 && peer.read(data) == -1, "end of stream");
            }
            check(selector.selectNow() == 0 && selector.keys().size() == 1, "deregister");
        }
        Result.check("NioSocketTest", Result.SUCCESS);
    }
}
