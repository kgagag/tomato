package tomato.test;

public class StringProbe {
    private static void emit(String key, int value) {
        System.out.println("@@string/" + key + "=" + value);
    }

    private static void emit(String key, boolean value) {
        emit(key, value ? 1 : 0);
    }

    public static void main(String[] args) {
        String text = new String(new char[] {'a', '中', '\ud83c', '\udf45', 'a', '\ud800'});
        String lower = new String("user-agent");
        String upper = new String("UTF-8");
        emit("lowerIdentity", lower.toLowerCase(java.util.Locale.ROOT) == lower);
        emit("upperIdentity", upper.toUpperCase(java.util.Locale.ROOT) == upper);
        emit("turkish", "I".toLowerCase(new java.util.Locale("tr")).charAt(0));
        emit("unicodeUpper", "ß".toUpperCase(java.util.Locale.ROOT).length());
        emit("replaceIdentity", lower.replace('.', '/') == lower);
        emit("replaceValue", lower.replace('-', '.').charAt(4));
        emit("length", text.length());
        emit("empty", "".isEmpty() && !text.isEmpty());
        emit("high", text.charAt(2));
        emit("low", text.charAt(3));
        emit("hash", text.hashCode());
        emit("cachedHash", text.hashCode());
        emit("zeroHash", new String(new char[] {0}).hashCode());
        emit("equal", text.equals(new String(text.toCharArray())));
        emit("different", text.equals("a中🍅a"));
        emit("other", text.equals(new char[0]));
        emit("null", text.equals(null));
        emit("compare", text.compareTo("aA"));
        emit("lengthDiff", text.compareTo("a中"));
        emit("prefix", text.startsWith("a中"));
        emit("negativeOffset", text.startsWith("", -1));
        emit("endOffset", text.startsWith("", text.length()));
        emit("largeOffset", text.startsWith("a", Integer.MAX_VALUE));
        // 用 char[] 保留单独的高代理项，隔离 class 文件的字符串解码。
        emit("suffix", text.endsWith(new String(new char[] {'a', '\ud800'})));
        emit("search", text.indexOf("🍅"));
        emit("middle", text.indexOf("🍅", 3));
        emit("emptySearch", text.indexOf("", Integer.MAX_VALUE));
        emit("negativeSearch", text.indexOf("a", Integer.MIN_VALUE));
        emit("repeat", text.indexOf('a', 1));
        emit("singleUnit", text.indexOf(0xd800));
        emit("codePoint", text.indexOf(0x1f345));
        emit("invalid", text.indexOf(0x110000));
        try {
            text.charAt(-1);
            throw new AssertionError();
        } catch (StringIndexOutOfBoundsException expected) {
            emit("bounds", true);
        }
        try {
            text.startsWith(null, 0);
            throw new AssertionError();
        } catch (NullPointerException expected) {
            emit("nullPrefix", true);
        }
    }
}
