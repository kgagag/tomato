package tomato.test;

import io.netty.bootstrap.Bootstrap;
import io.netty.bootstrap.ServerBootstrap;
import io.netty.buffer.ByteBuf;
import io.netty.buffer.PooledByteBufAllocator;
import io.netty.buffer.Unpooled;
import io.netty.channel.Channel;
import io.netty.channel.ChannelHandler;
import io.netty.channel.ChannelHandlerContext;
import io.netty.channel.ChannelInboundHandlerAdapter;
import io.netty.channel.embedded.EmbeddedChannel;
import io.netty.channel.nio.NioEventLoopGroup;
import io.netty.channel.socket.nio.NioServerSocketChannel;
import io.netty.channel.socket.nio.NioSocketChannel;
import io.netty.handler.codec.LineBasedFrameDecoder;
import io.netty.handler.codec.string.StringDecoder;
import io.netty.handler.codec.string.StringEncoder;
import io.netty.util.internal.PlatformDependent;

import java.io.DataInputStream;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.util.Arrays;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.TimeUnit;

import static java.nio.charset.StandardCharsets.UTF_8;

public class NettyChecks {
    private static void check(boolean ok, String message) {
        if (!ok) throw new AssertionError(message);
    }

    private static void buffer(ByteBuf buf, boolean direct) {
        try {
            check(buf.isDirect() == direct, "storage");
            buf.writeInt(0x01234567).writeLongLE(0x1020304050607080L);
            buf.writeCharSequence("番茄", UTF_8);
            check(buf.readInt() == 0x01234567, "int");
            check(buf.readLongLE() == 0x1020304050607080L, "long LE");
            ByteBuf view = buf.readRetainedSlice(buf.readableBytes());
            try {
                check("番茄".equals(view.toString(UTF_8)), "UTF-8 slice");
            } finally {
                view.release();
            }
            check(buf.refCnt() == 1 && !buf.isReadable(), "reference count");
        } finally {
            buf.release();
        }
    }

    private static void codec() {
        EmbeddedChannel ch = new EmbeddedChannel(new LineBasedFrameDecoder(1024),
                new StringDecoder(UTF_8), new StringEncoder(UTF_8));
        try {
            byte[] data = "番茄\nnetty\r\n".getBytes(UTF_8);
            check(!ch.writeInbound(Unpooled.wrappedBuffer(data, 0, 2)), "partial UTF-8");
            check(ch.writeInbound(Unpooled.wrappedBuffer(data, 2, data.length - 2)), "frames");
            check("番茄".equals(ch.readInbound()) && "netty".equals(ch.readInbound()), "decode");
            check(ch.readInbound() == null, "extra frame");
            check(ch.writeOutbound("回复"), "encode");
            ByteBuf result = ch.readOutbound();
            try {
                check("回复".equals(result.toString(UTF_8)), "encoded bytes");
            } finally {
                result.release();
            }
        } finally {
            ch.finishAndReleaseAll();
        }
    }

    @ChannelHandler.Sharable
    private static class Echo extends ChannelInboundHandlerAdapter {
        @Override public void channelRead(ChannelHandlerContext ctx, Object message) {
            ctx.writeAndFlush(message);
        }
    }

    // Check each endpoint against a plain JDK socket before testing both together.
    private static void exchange(Socket socket) throws Exception {
        socket.setSoTimeout(15000);
        DataInputStream in = new DataInputStream(socket.getInputStream());
        for (String text : new String[]{"hello", "番茄 Netty", "third"}) {
            byte[] sent = text.getBytes(UTF_8);
            socket.getOutputStream().write(sent);
            byte[] received = new byte[sent.length];
            in.readFully(received);
            check(Arrays.equals(sent, received), "echo mismatch");
        }
    }

    private static void multipleConnections(Channel server) throws Exception {
        try (Socket first = new Socket(); Socket second = new Socket()) {
            first.connect(server.localAddress(), 10000);
            second.connect(server.localAddress(), 10000);
            first.setSoTimeout(15000);
            byte[] sent = new byte[65537];
            for (int i = 0; i < sent.length; i++) sent[i] = (byte) (i * 31 + (i >>> 8));
            // Keep a large reply pending while the other connection exchanges short messages.
            first.getOutputStream().write(sent);
            exchange(second);
            byte[] received = new byte[sent.length];
            new DataInputStream(first.getInputStream()).readFully(received);
            check(Arrays.equals(sent, received), "large echo mismatch");
            exchange(first);
        }
    }

    private static void duplex(NioEventLoopGroup group, Channel server) throws Exception {
        byte[] expected = "hello, 番茄".getBytes(UTF_8);
        CompletableFuture<byte[]> reply = new CompletableFuture<>();
        Channel client = new Bootstrap().group(group).channel(NioSocketChannel.class)
                .handler(new ChannelInboundHandlerAdapter() {
                    final byte[] received = new byte[expected.length];
                    int offset;
                    @Override public void channelRead(ChannelHandlerContext ctx, Object message) {
                        ByteBuf data = (ByteBuf) message;
                        try {
                            int n = data.readableBytes();
                            data.readBytes(received, offset, n);
                            offset += n;
                            if (offset == received.length) reply.complete(received);
                        } finally {
                            data.release();
                        }
                    }
                    @Override public void exceptionCaught(ChannelHandlerContext ctx, Throwable error) {
                        reply.completeExceptionally(error);
                    }
                }).connect(server.localAddress()).sync().channel();
        try {
            // Queue both buffers before flushing so Netty can gather them in one write.
            client.write(Unpooled.copiedBuffer("hello, ", UTF_8));
            client.writeAndFlush(Unpooled.copiedBuffer("番茄", UTF_8)).sync();
            check(Arrays.equals(expected, reply.get(10, TimeUnit.SECONDS)), "duplex echo");
        } finally {
            client.close().sync();
        }
    }

    private static void network(String scenario) throws Exception {
        InetAddress host = InetAddress.getByName("127.0.0.1");
        NioEventLoopGroup group = new NioEventLoopGroup(scenario.equals("multi") ? 2 : 1);
        try {
            if (scenario.equals("loop")) {
                int result = group.next().schedule(() -> 42, 5, TimeUnit.MILLISECONDS).sync().getNow();
                check(result == 42, "scheduled task");
            } else if (scenario.equals("server") || scenario.equals("multi") || scenario.equals("duplex")) {
                Channel server = new ServerBootstrap().group(group).channel(NioServerSocketChannel.class)
                        .childHandler(new Echo()).bind(host, 0).sync().channel();
                try {
                    if (scenario.equals("duplex")) {
                        duplex(group, server);
                    } else if (scenario.equals("multi")) {
                        multipleConnections(server);
                    } else {
                        try (Socket peer = new Socket()) {
                            peer.connect(server.localAddress(), 10000);
                            exchange(peer);
                        }
                    }
                } finally {
                    server.close().sync();
                }
            } else if (scenario.equals("client")) {
                try (ServerSocket server = new ServerSocket(0, 10, host)) {
                    Channel client = new Bootstrap().group(group).channel(NioSocketChannel.class)
                            .handler(new Echo()).connect(new InetSocketAddress(host, server.getLocalPort()))
                            .sync().channel();
                    try (Socket peer = server.accept()) {
                        exchange(peer);
                    } finally {
                        client.close().sync();
                    }
                }
            } else {
                throw new IllegalArgumentException(scenario);
            }
        } finally {
            group.shutdownGracefully(0, 5, TimeUnit.SECONDS).sync();
        }
    }

    public static void main(String[] args) throws Exception {
        String scenario = args[0];
        switch (scenario) {
            case "heap": buffer(Unpooled.buffer(4), false); break;
            case "direct": buffer(Unpooled.directBuffer(4), true); break;
            case "pooled": buffer(PooledByteBufAllocator.DEFAULT.directBuffer(4), true); break;
            case "codec": codec(); break;
            default: network(scenario);
        }
        System.err.println("Netty Unsafe enabled: " + PlatformDependent.hasUnsafe());
        System.out.println("Netty " + scenario + " passed");
    }
}
