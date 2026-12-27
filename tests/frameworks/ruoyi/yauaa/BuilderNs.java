package nl.basjes.parse.useragent.analyze;

import java.util.Arrays;
import nl.basjes.parse.useragent.analyze.PathNs.Edge;

/** Java 8 path concatenation on the actual edges of PathNs' two parse trees. */
public final class BuilderNs {
    static final String[] CASES = {
        "original", "preSized", "reuse", "preDigits", "twoStrings", "concat",
        "newBuilder", "newChars", "ensureCapacity", "appendChar", "appendInt",
        "appendDigitText", "appendName", "appendPrefix", "appendAll", "toString",
        "getChars", "arraycopy", "copyOf", "charParens", "sizedCharParens",
        "appendOne", "copy1", "copy2", "copy16", "copy17"
    };
    final Edge[] edges;
    final int n;
    final String[] keys, digits, results;
    final StringBuilder[] filled, work, fresh;
    final char[][] chars, copies;
    final StringBuilder shared;
    final int capacity;
    final char[] fixed = "agent.(1)product.".toCharArray();

    BuilderNs() throws Exception {
        edges = new PathNs().edges;
        n = edges.length;
        keys = new String[n];
        digits = new String[n];
        results = new String[n];
        filled = new StringBuilder[n];
        work = new StringBuilder[n];
        fresh = new StringBuilder[n];
        chars = new char[n][];
        copies = new char[n][];
        int max = 0;
        for (int i = 0; i < n; i++) {
            Edge e = edges[i];
            keys[i] = e.prefix.concat(e.node.suffix[e.number]);
            max = Math.max(max, keys[i].length());
            digits[i] = Integer.toString(e.number);
            filled[i] = new StringBuilder(keys[i]);
            chars[i] = e.prefix.toCharArray();
        }
        capacity = max;
        shared = new StringBuilder(capacity);
        for (int i = 0; i < n; i++) work[i] = new StringBuilder(capacity);
    }

    void original() {
        for (int i = 0; i < n; i++) {
            Edge e = edges[i];
            results[i] = e.prefix + '.' + "(" + e.number + ")" + e.node.name;
        }
    }

    void preSized() {
        for (int i = 0; i < n; i++) {
            Edge e = edges[i];
            results[i] = new StringBuilder(capacity).append(e.prefix).append('.').append("(")
                    .append(e.number).append(")").append(e.node.name).toString();
        }
    }

    void reuse() {
        for (int i = 0; i < n; i++) {
            Edge e = edges[i];
            shared.setLength(0);
            results[i] = shared.append(e.prefix).append('.').append("(").append(e.number)
                    .append(")").append(e.node.name).toString();
        }
    }

    void preDigits() {
        for (int i = 0; i < n; i++) {
            Edge e = edges[i];
            results[i] = e.prefix + '.' + "(" + digits[i] + ")" + e.node.name;
        }
    }

    void twoStrings() {
        for (int i = 0; i < n; i++) {
            Edge e = edges[i];
            results[i] = e.prefix + e.node.suffix[e.number];
        }
    }

    void concat() {
        for (int i = 0; i < n; i++) {
            Edge e = edges[i];
            results[i] = e.prefix.concat(e.node.suffix[e.number]);
        }
    }

    void newBuilder() {
        for (int i = 0; i < n; i++) fresh[i] = new StringBuilder();
    }

    void newChars() {
        for (int i = 0; i < n; i++) copies[i] = new char[16];
    }

    void grow() {
        for (int i = 0; i < n; i++) fresh[i].ensureCapacity(edges[i].prefix.length());
    }

    void appendChar() {
        for (int i = 0; i < n; i++) work[i].append('.');
    }

    void appendInt() {
        for (int i = 0; i < n; i++) work[i].append(edges[i].number);
    }

    void appendDigitText() {
        for (int i = 0; i < n; i++) work[i].append(digits[i]);
    }

    void appendName() {
        for (int i = 0; i < n; i++) work[i].append(edges[i].node.name);
    }

    void appendPrefix() {
        for (int i = 0; i < n; i++) work[i].append(edges[i].prefix);
    }

    void appendAll() {
        for (int i = 0; i < n; i++) {
            Edge e = edges[i];
            work[i].append(e.prefix).append('.').append("(").append(e.number).append(")").append(e.node.name);
        }
    }

    void materialize() {
        for (int i = 0; i < n; i++) results[i] = filled[i].toString();
    }

    void getChars() {
        for (int i = 0; i < n; i++) {
            String s = edges[i].prefix;
            s.getChars(0, s.length(), copies[i], 0);
        }
    }

    void arraycopy() {
        for (int i = 0; i < n; i++) System.arraycopy(chars[i], 0, copies[i], 0, chars[i].length);
    }

    void copyOf() {
        for (int i = 0; i < n; i++) copies[i] = Arrays.copyOf(chars[i], chars[i].length);
    }

    void charParens() {
        for (int i = 0; i < n; i++) {
            Edge e = edges[i];
            results[i] = e.prefix + '.' + '(' + e.number + ')' + e.node.name;
        }
    }

    void sizedCharParens() {
        for (int i = 0; i < n; i++) {
            Edge e = edges[i];
            results[i] = new StringBuilder(capacity).append(e.prefix).append('.').append('(')
                    .append(e.number).append(')').append(e.node.name).toString();
        }
    }

    void appendOne() {
        for (int i = 0; i < n; i++) work[i].append(".");
    }

    void copyFixed(int length) {
        for (int i = 0; i < n; i++) System.arraycopy(fixed, 0, copies[i], 0, length);
    }

    // Reset outside the timed loop. Builders and destination arrays escape to the verifier.
    void prepare(String test) {
        if (test.equals("ensureCapacity")) newBuilder();
        if (test.startsWith("append")) for (StringBuilder b : work) b.setLength(0);
        if (test.equals("getChars") || test.equals("arraycopy"))
            for (int i = 0; i < n; i++) copies[i] = new char[chars[i].length];
        if (test.startsWith("copy") && !test.equals("copyOf"))
            for (int i = 0; i < n; i++) copies[i] = new char[fixed.length];
    }

    int verify(String test) {
        char[] fixedExpected = null;
        if (test.startsWith("copy") && !test.equals("copyOf")) {
            fixedExpected = new char[fixed.length];
            System.arraycopy(fixed, 0, fixedExpected, 0, Integer.parseInt(test.substring(4)));
        }
        int hash = 1;
        for (int i = 0; i < n; i++) {
            int value;
            if (test.equals("newBuilder") || test.equals("ensureCapacity")) {
                value = fresh[i].capacity();
                if (fresh[i].length() != 0 || value < (test.equals("newBuilder") ? 16 : edges[i].prefix.length()))
                    throw new AssertionError(test);
            } else if (test.equals("newChars") || test.equals("getChars") || test.equals("arraycopy")
                    || test.startsWith("copy")) {
                char[] expected = fixedExpected == null ? chars[i] : fixedExpected;
                if (test.equals("newChars") ? copies[i].length != 16 : !Arrays.equals(copies[i], expected))
                    throw new AssertionError(test);
                value = Arrays.hashCode(copies[i]);
            } else {
                String expected = keys[i];
                switch (test) {
                    case "appendChar": case "appendOne": expected = "."; break;
                    case "appendInt": case "appendDigitText": expected = digits[i]; break;
                    case "appendName": expected = edges[i].node.name; break;
                    case "appendPrefix": expected = edges[i].prefix; break;
                }
                if (test.startsWith("append") ? !expected.contentEquals(work[i]) : !expected.equals(results[i]))
                    throw new AssertionError(test + " at " + i);
                value = expected.hashCode();
            }
            hash = 31 * hash + value;
        }
        return hash;
    }

    public static void main(String[] args) throws Exception {
        BuilderNs b = new BuilderNs();
        Runnable[] tests = {b::original, b::preSized, b::reuse, b::preDigits, b::twoStrings, b::concat,
                b::newBuilder, b::newChars, b::grow, b::appendChar, b::appendInt, b::appendDigitText,
                b::appendName, b::appendPrefix, b::appendAll, b::materialize, b::getChars, b::arraycopy, b::copyOf,
                b::charParens, b::sizedCharParens, b::appendOne, () -> b.copyFixed(1), () -> b.copyFixed(2),
                () -> b.copyFixed(16), () -> b.copyFixed(17)};
        for (int r = -16; r < 9; r++) {
            for (int j = 0; j < tests.length; j++) {
                int t = (r + j + tests.length) % tests.length;
                if (args.length != 0 && !CASES[t].equals(args[0])) continue;
                long elapsed = 0;
                for (int k = 0; k < 4; k++) {
                    b.prepare(CASES[t]);
                    long start = System.nanoTime();
                    tests[t].run();
                    elapsed += System.nanoTime() - start;
                }
                int digest = b.verify(CASES[t]);
                if (r >= 0) System.out.println(CASES[t] + " " + r + " " + elapsed + " " + 4*b.n + " " + digest);
            }
        }
    }
}
