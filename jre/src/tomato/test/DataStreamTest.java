package tomato.test;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.EOFException;
import java.io.IOException;

public class DataStreamTest {
    public static int test() {
        try {
            ByteArrayOutputStream buf = new ByteArrayOutputStream();
            DataOutputStream out = new DataOutputStream(buf);
            out.writeInt(-12345);
            out.writeLong(0x123456789abcdef0L);
            out.writeUTF("中\0😀");
            DataInputStream in = new DataInputStream(new ByteArrayInputStream(buf.toByteArray()));
            if (in.readInt() != -12345 || in.readLong() != 0x123456789abcdef0L
                    || !in.readUTF().equals("中\0😀")) return Result.FAILED;
            try {
                in.readInt();
                return Result.FAILED;
            } catch (EOFException expected) {
                return Result.SUCCESS;
            }
        } catch (IOException unexpected) {
            return Result.FAILED;
        }
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
