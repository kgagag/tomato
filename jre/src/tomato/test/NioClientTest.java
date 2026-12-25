package tomato.test;

import java.net.ConnectException;
import java.net.InetSocketAddress;
import java.net.SocketAddress;
import java.net.SocketTimeoutException;
import java.nio.ByteBuffer;
import java.nio.channels.*;
import java.util.concurrent.CountDownLatch;

public class NioClientTest {
    private static void check(boolean ok, String step) {
        if (!ok) throw new AssertionError(step);
    }

    private static void connect(SocketChannel client, SocketAddress address, Selector selector)
            throws Exception {
        client.configureBlocking(false);
        if (!client.connect(address)) {
            check(client.isConnectionPending(), "connection pending");
            SelectionKey key = client.register(selector, SelectionKey.OP_CONNECT);
            check(selector.select(3000) == 1 && key.isConnectable(), "connect event");
            selector.selectedKeys().clear();
            check(client.finishConnect(), "finish connect");
            key.cancel();
            selector.selectNow();
        }
        check(client.isConnected() && !client.isConnectionPending(), "connected");
    }

    private static void vectors(ServerSocketChannel server) throws Exception {
        try (SocketChannel client = SocketChannel.open(); Selector selector = Selector.open()) {
            connect(client, server.getLocalAddress(), selector);
            try (SocketChannel peer = server.accept()) {
                check(peer.getRemoteAddress().equals(client.getLocalAddress()), "local address");
                ByteBuffer header = ByteBuffer.allocate(2);
                ByteBuffer body = ByteBuffer.allocateDirect(8);
                body.put(5, (byte) 99);
                ByteBuffer[] dst = {header, ByteBuffer.allocate(0), body};
                check(client.read(dst) == 0 && header.position() == 0, "would block");
                ByteBuffer first = ByteBuffer.allocateDirect(2);
                first.putShort((short) 0x0102).flip();
                ByteBuffer last = ByteBuffer.wrap(new byte[]{0, 3, 4, 5}, 1, 3);
                ByteBuffer[] src = {ByteBuffer.allocate(7), first, ByteBuffer.allocate(0), last};
                while (last.hasRemaining()) check(peer.write(src, 1, 3) > 0, "gather write");
                check(src[0].position() == 0 && !first.hasRemaining(), "write positions");
                peer.shutdownOutput();
                client.configureBlocking(true);
                long total = 0, n;
                while ((n = client.read(dst)) > 0) total += n;
                check(n == -1 && total == 5 && header.position() == 2 && body.position() == 3, "partial read and EOF");
                check(header.getShort(0) == 0x0102 && body.getShort(0) == 0x0304
                        && body.get(2) == 5 && body.get(5) == 99, "scatter contents");
                check(client.write(new ByteBuffer[]{ByteBuffer.allocate(0)}) == 0, "empty write");
            }
        }
    }

    private static void timeout(ServerSocketChannel server) throws Exception {
        try (SocketChannel client = SocketChannel.open()) {
            client.socket().connect(server.getLocalAddress(), 3000);
            client.socket().setSoTimeout(50);
            try (SocketChannel peer = server.accept()) {
                try {
                    client.socket().getInputStream().read();
                    throw new AssertionError("missing timeout");
                } catch (SocketTimeoutException expected) {
                    check(client.isBlocking() && client.isConnected(), "timeout changed state");
                }
                peer.write(ByteBuffer.wrap(new byte[]{42}));
                client.socket().setSoTimeout(3000);
                check(client.socket().getInputStream().read() == 42, "read after timeout");
            }
        }
    }

    private static void refused(SocketAddress address, boolean blocking) throws Exception {
        try (SocketChannel client = SocketChannel.open(); Selector selector = Selector.open()) {
            try {
                if (blocking) client.connect(address);
                else connect(client, address, selector);
                throw new AssertionError("connection to closed port");
            } catch (ConnectException expected) {
                check(!client.isOpen(), "failed connect left channel open");
            }
        }
    }

    private static void wake(SelectableChannel channel, boolean interrupt) throws Exception {
        CountDownLatch starting = new CountDownLatch(1);
        Throwable[] result = new Throwable[1];
        Thread worker = new Thread(() -> {
            ByteBuffer data = ByteBuffer.allocateDirect(8);
            starting.countDown();
            try {
                if (channel instanceof ServerSocketChannel) ((ServerSocketChannel) channel).accept();
                else ((SocketChannel) channel).read(data);
            } catch (Throwable e) {
                result[0] = e;
            }
        });
        worker.setDaemon(true);
        worker.start();
        starting.await();
        Thread.sleep(50);
        System.gc();
        if (interrupt) worker.interrupt();
        else channel.close();
        worker.join(3000);
        check(!worker.isAlive(), "blocked on closed channel");
        Class<?> expected = interrupt ? ClosedByInterruptException.class : AsynchronousCloseException.class;
        check(result[0] != null && result[0].getClass() == expected, "unexpected close result " + result[0]);
    }

    public static void main(String[] args) throws Exception {
        SocketAddress address;
        try (ServerSocketChannel server = ServerSocketChannel.open()) {
            server.bind(new InetSocketAddress("127.0.0.1", 0));
            address = server.getLocalAddress();
            vectors(server);
            timeout(server);
            for (boolean interrupt : new boolean[]{false, true}) {
                try (SocketChannel client = SocketChannel.open(address); SocketChannel peer = server.accept()) {
                    check(client.isConnected() && peer.isConnected(), "blocking connect");
                    wake(client, interrupt);
                }
            }
            wake(server, false);
        }
        refused(address, true);
        refused(address, false);
        Result.check("NioClientTest", Result.SUCCESS);
    }
}
