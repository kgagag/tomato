import java.io.*;
import java.net.*;
import java.nio.*;
import java.nio.channels.*;

public class PlatformProbe {
    public static void main(String[] args) throws Exception {
        File f = new File("tomato-" + System.nanoTime() + ".test");
        if (!f.createNewFile()) throw new AssertionError("create");
        try {
            try (FileOutputStream out = new FileOutputStream(f)) {
                if (out.getChannel().write(ByteBuffer.wrap(new byte[] {7, 9})) != 2)
                    throw new AssertionError("write");
            }
            try (FileInputStream in = new FileInputStream(f)) {
                FileChannel channel = in.getChannel();
                ByteBuffer buffer = ByteBuffer.allocateDirect(2);
                if (channel.read(buffer) != 2 || buffer.getShort(0) != 0x709)
                    throw new AssertionError("read");
                if (channel.size() != 2 || channel.position() != 2)
                    throw new AssertionError("size or position");
                channel.position(1);
                if (in.read() != 9 || channel.position() != 2)
                    throw new AssertionError("shared file position");
            }
        } finally {
            if (!f.delete()) throw new AssertionError("delete");
        }
        System.out.println("FileChannel passed");
        try (Selector selector = Selector.open();
             ServerSocketChannel server = ServerSocketChannel.open()) {
            server.bind(new InetSocketAddress("127.0.0.1", 0));
            server.configureBlocking(false);
            SelectionKey key = server.register(selector, SelectionKey.OP_ACCEPT);
            selector.wakeup();
            if (selector.select(1000) != 0) throw new AssertionError("wakeup");
            try (SocketChannel client = SocketChannel.open(server.getLocalAddress())) {
                if (selector.select(2000) != 1 || !key.isAcceptable())
                    throw new AssertionError("accept");
                selector.selectedKeys().clear();
                try (SocketChannel peer = server.accept()) {
                    peer.configureBlocking(false);
                    SelectionKey read = peer.register(selector, SelectionKey.OP_READ);
                    client.write(ByteBuffer.wrap(new byte[] {42}));
                    if (selector.select(2000) != 1 || !read.isReadable())
                        throw new AssertionError("select");
                    ByteBuffer data = ByteBuffer.allocate(1);
                    if (peer.read(data) != 1 || data.get(0) != 42)
                        throw new AssertionError("socket data");
                }
            }
        }
        System.out.println("Selector passed");
    }
}
