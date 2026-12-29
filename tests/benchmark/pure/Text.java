final class Text extends Input {
    // Append signed decimals without negating MIN_VALUE or calling Integer.toString.
    static final class Buffer {
        final char[] chars;
        int size;
        Buffer(int capacity) { chars = new char[capacity]; }
        void put(char c) { chars[size++] = c; }
        void append(char[] word) {
            for (int i = 0; i < word.length; i++) put(word[i]);
        }
        void decimal(int n) {
            if (n < 0) put('-');
            else n = -n;
            int start = size;
            do {
                put((char)('0' - n % 10));
                n /= 10;
            } while (n != 0);
            for (int i = start, j = size - 1; i < j; i++, j--) {
                char c = chars[i];
                chars[i] = chars[j];
                chars[j] = c;
            }
        }
        int checksum() { return hash(chars, size); }
    }

    private final char[][] words = new char[256][24], others = new char[256][24];
    Text(int seed) {
        super(seed);
        for (int i = 0; i < words.length; i++) {
            for (int j = 0; j < 24; j++) words[i][j] = others[i][j] = (char)next();
            if ((i & 1) != 0) others[i][data[i] & 15]++;
        }
    }

    private static int hash(char[] text, int length) {
        int h = 0;
        for (int i = 0; i < length; i++) h = 31 * h + text[i];
        return h;
    }

    int textHash() {
        int sum = 0;
        for (int i = 0; i < words.length; i++) sum += hash(words[i], words[i].length);
        return sum;
    }

    private static int compare(char[] x, char[] y) {
        int i = 0;
        while (i < x.length && i < y.length) {
            if (x[i] != y[i]) return x[i] - y[i];
            i++;
        }
        return x.length - y.length;
    }

    int textCompare() {
        int h = 1;
        for (int i = 0; i < words.length; i++) h = h * 31 + compare(words[i], others[i]);
        return h;
    }

    int joinText() {
        Buffer b = new Buffer(256 * 25);
        for (int i = 0; i < words.length; i++) {
            b.append(words[i]);
            b.put(',');
        }
        return b.checksum();
    }

    int formatInt() {
        Buffer b = new Buffer(256 * 12);
        for (int i = 0; i < 256; i++) {
            b.decimal(data[i]);
            b.put(',');
        }
        return b.checksum();
    }
}
