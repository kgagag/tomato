package tomato.test;

import java.io.File;
import java.io.FileDescriptor;
import java.io.FileOutputStream;
import java.io.IOException;

public class FileDescriptorTest {
    public static int test() throws IOException {
        File f = FileTest.create();
        try {
            FileOutputStream first = new FileOutputStream(f);
            FileDescriptor fd = first.getFD();
            if (!fd.valid()) return Result.FAILED;
            FileOutputStream other = new FileOutputStream(fd);
            first.write(1);
            other.write(2);
            other.close();
            first.close();
            if (fd.valid() || f.length() != 2) return Result.FAILED;
            try {
                first.write(3);
                return Result.FAILED;
            } catch (IOException expected) {
                return Result.SUCCESS;
            }
        } finally {
            FileTest.remove(f);
        }
    }

    public static void main(String[] args) throws IOException {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
