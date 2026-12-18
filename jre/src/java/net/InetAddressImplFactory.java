package java.net;

import java.io.IOException;
import java.util.Arrays;

// 沿用 JDK 的地址解析、缓存和回环地址逻辑。主机名交给 Rust 在运行时锁外解析。
class InetAddressImplFactory extends Inet6AddressImpl {
    static InetAddressImpl create() {
        // JDK 8 由 URLClassLoader 初始化 JavaNetAccess，供 JSSE 读取原始主机名。
        // Tomato 的系统加载器不继承 URLClassLoader，首次使用网络时才初始化它。
        try {
            Class.forName("java.net.URLClassLoader");
        } catch (ClassNotFoundException ex) {
            throw new ExceptionInInitializerError(ex);
        }
        return new InetAddressImplFactory();
    }

    private static native int lookup0(String host, byte[] result) throws IOException;

    public InetAddress[] lookupAllHostAddr(String host) throws UnknownHostException {
        // 每条记录为长度 (4 或 16) 和网络字节序的地址。缓冲区不足时重试。
        byte[] bytes = new byte[256];
        int length;
        try {
            while ((length = lookup0(host, bytes)) == 0) bytes = new byte[bytes.length * 2];
        } catch (IOException ex) {
            UnknownHostException error = new UnknownHostException(host);
            error.initCause(ex);
            throw error;
        }
        if (length < 0) throw new UnknownHostException(host);
        int count = 0;
        for (int i = 0; i < length; i += 1 + bytes[i]) count++;
        InetAddress[] addresses = new InetAddress[count];
        for (int i = 0, n = 0; i < length; n++) {
            int size = bytes[i++];
            addresses[n] = InetAddress.getByAddress(host, Arrays.copyOfRange(bytes, i, i + size));
            i += size;
        }
        return addresses;
    }

    public String getHostByAddr(byte[] address) throws UnknownHostException {
        // 暂无反向 DNS。InetAddress 会回退到数字地址。
        throw new UnknownHostException();
    }
}
