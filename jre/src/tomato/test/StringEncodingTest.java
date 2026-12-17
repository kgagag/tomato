package tomato.test;

public class StringEncodingTest {
    public static int testLiteral() {
        String s = "中\0😀";
        return s.length() == 4 && s.charAt(0) == '中' && s.charAt(1) == 0
                && s.charAt(2) == 0xd83d && s.charAt(3) == 0xde00
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testRoundTrip() {
        String text = "A中😀";
        byte[] bytes = text.getBytes();
        return bytes.length == 8 && bytes[4] == (byte) 0xf0 && bytes[7] == (byte) 0x80
                && new String(bytes).equals(text) ? Result.SUCCESS : Result.FAILED;
    }

    public static int testSlice() {
        byte[] bytes = {65, 66, 67, 68};
        return new String(bytes, 1, 2).equals("BC") && new String(bytes, 4, 0).length() == 0
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testMalformedInput() {
        byte[] invalid = {(byte) 0xff};
        char[] unpaired = {0xd83d};
        byte[] encoded = new String(unpaired).getBytes();
        return new String(invalid).charAt(0) == 0xfffd && encoded.length == 1 && encoded[0] == '?'
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (testLiteral() != Result.SUCCESS) throw new AssertionError("testLiteral");
        if (testRoundTrip() != Result.SUCCESS) throw new AssertionError("testRoundTrip");
        if (testSlice() != Result.SUCCESS) throw new AssertionError("testSlice");
        if (testMalformedInput() != Result.SUCCESS) throw new AssertionError("testMalformedInput");
    }
}
