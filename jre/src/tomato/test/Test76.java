package tomato.test;

import java.io.File;
import java.io.IOException;

public class Test76 {
    public int test() throws IOException {
        File file = FileTest.create();
        try {
            return file.isFile() && !file.createNewFile() ? Result.SUCCESS : Result.FAILED;
        } finally {
            FileTest.remove(file);
        }
    }
}
