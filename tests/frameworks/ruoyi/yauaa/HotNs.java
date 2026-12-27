import java.util.*;
import nl.basjes.parse.useragent.parser.UserAgentTreeWalkerParser;
import nl.basjes.parse.useragent.yauaa.shaded.org.antlr.v4.runtime.*;

public final class HotNs {
    static final int N = 1024;
    static final int BATCHES = 1024;
    static volatile int sink;
    final int[] raw = new int[N];
    final Integer[] keys = new Integer[N];
    final ArrayList<Integer> list = new ArrayList<>();
    final LinkedList<Integer> linked = new LinkedList<>();
    final HashMap<Integer,Integer> map = new HashMap<>();
    final ArrayList<Token> tokens = new ArrayList<>();
    final BufferedTokenStream stream;
    final UserAgentTreeWalkerParser parser;

    HotNs() {
        Random random = new Random(734);
        for (int i = 0; i < N; ++i) {
            int x = random.nextInt();
            raw[i] = x;
            keys[i] = i + 1000;
            list.add(x);
            linked.add(x);
            map.put(keys[i], x);
            tokens.add(new CommonToken(1 + (x & 31)));
        }
        stream = new BufferedTokenStream(new ListTokenSource(tokens));
        stream.fill();
        stream.seek(0);
        parser = new UserAgentTreeWalkerParser(stream);
    }

    // Each call processes 1024 items. The caller varies the order on every pass.
    int array(int k) {
        int s = 0;
        for (int i = 0; i < N; ++i) s += raw[i ^ k];
        return s;
    }

    int max(int k) {
        int s = 0;
        for (int i = 0; i < N; ++i) s += Math.max(0, raw[i ^ k]);
        return s;
    }

    int state(int k) {
        int s = 0;
        for (int i = 0; i < N; ++i) {
            parser.setState(raw[i ^ k]);
            s += parser.getState();
        }
        return s;
    }

    int get(int k) {
        int s = 0;
        for (int i = 0; i < N; ++i) s += list.get(i ^ k);
        return s;
    }

    int lookup(int k) {
        int s = 0;
        for (int i = 0; i < N; ++i) s += map.get(keys[i ^ k]);
        return s;
    }

    int traverse() {
        int s = 0;
        for (Integer x : list) s += x;
        return s;
    }

    int chain() {
        int s = 0;
        for (Integer x : linked) s += x;
        return s;
    }

    int token(int k) {
        int s = 0;
        for (int i = 0; i < N; ++i) s += tokens.get(i ^ k).getType();
        return s;
    }

    int buffered(int k) {
        int s = 0;
        for (int i = 0; i < N; ++i) s += stream.get(i ^ k).getType();
        return s;
    }

    int lookahead(int k) {
        int s = 0;
        for (int i = 0; i < N; ++i) s += stream.LA((i ^ k) + 1);
        return s;
    }

    int batch(int test, int k) {
        switch (test) {
            case 0: return array(k);
            case 1: return max(k);
            case 2: return state(k);
            case 3: return get(k);
            case 4: return traverse();
            case 5: return chain();
            case 6: return lookup(k);
            case 7: return token(k);
            case 8: return buffered(k);
            default: return lookahead(k);
        }
    }
    static final String[] NAMES = {
        "intArray", "MathMax", "setGetState", "arrayGet", "arrayIter",
        "linkedIter", "mapGet", "tokenType", "bufferGet", "streamLA"
    };

    public static void main(String[] args) {
        HotNs bench = new HotNs();
        for (int t = 0; t < NAMES.length; ++t) {
            for (int run = -6; run < 7; ++run) {
                int sum = 1;
                long start = System.nanoTime();
                for (int b = 0; b < BATCHES; ++b) sum = 31 * sum + bench.batch(t, b & (N - 1));
                long elapsed = System.nanoTime() - start;
                sink = sum;
                if (run >= 0) System.out.println(NAMES[t] + " " + run + " " + elapsed + " " + (BATCHES * N) + " " + sum);
            }
        }
    }
}
