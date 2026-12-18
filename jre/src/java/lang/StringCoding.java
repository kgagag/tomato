package java.lang;

import java.io.UnsupportedEncodingException;
import java.nio.ByteBuffer;
import java.nio.CharBuffer;
import java.nio.charset.Charset;
import java.nio.charset.IllegalCharsetNameException;
import java.nio.charset.UnsupportedCharsetException;

final class StringCoding {
    // 默认 UTF-8 仍然走 native，避免启动期间递归初始化 Charset。
    private static boolean utf8(String name) {
        return "UTF-8".equalsIgnoreCase(name) || "UTF8".equalsIgnoreCase(name);
    }

    private static Charset charset(String name) throws UnsupportedEncodingException {
        try {
            return Charset.forName(name);
        } catch (IllegalCharsetNameException | UnsupportedCharsetException e) {
            throw new UnsupportedEncodingException(name);
        }
    }

    static byte[] encode(char[] chars, int off, int len) {
        return encode0(chars, off, len);
    }

    static byte[] encode(String name, char[] chars, int off, int len) throws UnsupportedEncodingException {
        return utf8(name) ? encode0(chars, off, len) : encode(charset(name), chars, off, len);
    }

    static byte[] encode(Charset cs, char[] chars, int off, int len) {
        if (utf8(cs.name())) return encode0(chars, off, len);
        ByteBuffer bytes = cs.encode(CharBuffer.wrap(chars, off, len));
        byte[] result = new byte[bytes.remaining()];
        bytes.get(result);
        return result;
    }

    static char[] decode(byte[] bytes, int off, int len) {
        return decode0(bytes, off, len);
    }

    static char[] decode(String name, byte[] bytes, int off, int len) throws UnsupportedEncodingException {
        return utf8(name) ? decode0(bytes, off, len) : decode(charset(name), bytes, off, len);
    }

    static char[] decode(Charset cs, byte[] bytes, int off, int len) {
        if (utf8(cs.name())) return decode0(bytes, off, len);
        CharBuffer chars = cs.decode(ByteBuffer.wrap(bytes, off, len));
        char[] result = new char[chars.remaining()];
        chars.get(result);
        return result;
    }

    private static native byte[] encode0(char[] chars, int off, int len);
    private static native char[] decode0(byte[] bytes, int off, int len);
}
