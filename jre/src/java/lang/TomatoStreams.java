package java.lang;

import java.io.FileDescriptor;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.PrintStream;

// 等 System.<clinit> 写完初始的 null 后再安装标准流。
final class TomatoStreams {
    static {
        System.setIn(new FileInputStream(FileDescriptor.in));
        System.setOut(new PrintStream(new FileOutputStream(FileDescriptor.out), true));
        System.setErr(new PrintStream(new FileOutputStream(FileDescriptor.err), true));
    }

    static void uncaught(Throwable error) {
        System.err.print("Exception in thread \"main\" ");
        error.printStackTrace();
    }
}
