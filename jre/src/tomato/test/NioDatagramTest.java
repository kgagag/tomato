package tomato.test;

import java.net.InetSocketAddress;
import java.net.SocketAddress;
import java.net.StandardSocketOptions;
import java.nio.ByteBuffer;
import java.nio.channels.DatagramChannel;
import java.nio.channels.SelectionKey;
import java.nio.channels.Selector;

public class NioDatagramTest {
    private static void check(boolean ok, String step) {
        if (!ok) throw new AssertionError(step);
    }

    public static void main(String[] args) throws Exception {
        try (DatagramChannel first = DatagramChannel.open();
             DatagramChannel second = DatagramChannel.open();
             Selector selector = Selector.open()) {
            first.bind(new InetSocketAddress("127.0.0.1", 0));
            second.bind(new InetSocketAddress("127.0.0.1", 0));
            SocketAddress a = first.getLocalAddress(), b = second.getLocalAddress();
            second.setOption(StandardSocketOptions.SO_BROADCAST, false);
            check(!second.getOption(StandardSocketOptions.SO_BROADCAST), "broadcast option");
            second.configureBlocking(false);
            SelectionKey key = second.register(selector, SelectionKey.OP_READ);
            ByteBuffer data = ByteBuffer.allocateDirect(8);
            check(second.receive(data) == null, "nonblocking receive");
            check(first.send(ByteBuffer.wrap(new byte[]{1, 2, 3}), b) == 3, "send");
            check(selector.select(3000) == 1 && key.isReadable(), "read event");
            selector.selectedKeys().clear();
            data.limit(2);
            check(a.equals(second.receive(data)) && data.position() == 2
                    && data.getShort(0) == 0x0102, "sender and truncation");
            data.clear();
            check(second.receive(data) == null, "discard truncated remainder");
            data.putInt(42).flip();
            check(second.send(data, a) == 4, "reply");
            ByteBuffer reply = ByteBuffer.allocate(4);
            check(b.equals(first.receive(reply)) && reply.getInt(0) == 42, "heap reply");
            first.connect(b);
            second.connect(a);
            check(first.write(ByteBuffer.wrap(new byte[]{7})) == 1, "connected write");
            data.clear();
            check(selector.select(3000) == 1 && second.read(data) == 1 && data.get(0) == 7, "connected read");
            second.disconnect();
            check(!second.isConnected() && second.getRemoteAddress() == null, "disconnect");
        }
        Result.check("NioDatagramTest", Result.SUCCESS);
    }
}
