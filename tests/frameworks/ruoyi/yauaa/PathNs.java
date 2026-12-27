package nl.basjes.parse.useragent.analyze;

import java.lang.reflect.Constructor;
import java.lang.reflect.Method;
import java.util.*;
import nl.basjes.parse.useragent.parser.UserAgentTreeWalkerLexer;
import nl.basjes.parse.useragent.parser.UserAgentTreeWalkerParser;
import nl.basjes.parse.useragent.parser.UserAgentTreeWalkerParser.*;
import nl.basjes.parse.useragent.yauaa.shaded.org.antlr.v4.runtime.*;
import nl.basjes.parse.useragent.yauaa.shaded.org.antlr.v4.runtime.tree.*;

/** Two RuoYi rules, parsed once. The sink replaces index writes, never the Yauaa walk. */
public final class PathNs extends Matcher {
    static final String[] RULES = {
        "agent.product.comments.entry=\"googleweblight\"",
        "agent.(1-8)product.comments.entry.(1-8)product.name?NamedGoogleRobots"
    };
    static final String[] CASES = {
        "yauaa", "mapLambda", "lambda", "direct", "cacheText", "cacheRange", "cacheBoth",
        "suffix", "buffer", "tokenText", "buildStep", "concatStep", "lowerCase", "loop", "recursive",
        "rangeVisit", "yauaaCachedToken"
    };
    static final int KEYS = 400 + 2560;
    static final int BATCH = 3;
    static volatile int sink;
    final Method calculate;
    final MatcherAction[] actions = new MatcherAction[2];
    final ParserRuleContext[] trees = new ParserRuleContext[2];
    final Node[] roots = new Node[2];
    final String[] output = new String[KEYS];
    int pos;

    @Override public void informMeAbout(MatcherAction action, String key) {
        output[pos++] = key;
    }

    interface Handler { void visit(PathNs p, Node n, String prefix); }
    static final Map<Class<?>, Handler> DISPATCH = new HashMap<>();
    static {
        DISPATCH.put(StepDownContext.class, PathNs::down);
        DISPATCH.put(StepEqualsValueContext.class, PathNs::equal);
    }

    static final class Node {
        final PathContext context;
        final Handler handler;
        StepDownContext step;
        NumberRangeList range;
        Node next;
        String name;
        String[] suffix;
        Node(PathContext path) {
            context = path;
            handler = DISPATCH.get(path.getClass());
            if (path instanceof StepDownContext) {
                step = (StepDownContext)path;
                name = step.name.getText();
                range = NumberRangeVisitor.getList(step.numberRange());
                suffix = new String[range.getEnd() + 1];
                for (int i : range) suffix[i] = ".(" + i + ")" + name;
                next = new Node(step.nextStep);
            } else if (!(path instanceof StepEqualsValueContext || path instanceof StepIsInSetContext)) {
                throw new AssertionError(path.getClass());
            }
        }
    }

    static StepDownContext firstStep(ParseTree t) {
        if (t instanceof StepDownContext) return (StepDownContext)t;
        for (int i = 0; i < t.getChildCount(); i++) {
            StepDownContext step = firstStep(t.getChild(i));
            if (step != null) return step;
        }
        return null;
    }

    PathNs() throws Exception {
        super(null);
        calculate = MatcherAction.class.getDeclaredMethod("calculateInformPath",
                MatcherAction.class, String.class, ParserRuleContext.class);
        calculate.setAccessible(true);
        Constructor<?> unquote = Class.forName(MatcherAction.class.getName() + "$UnQuoteValues")
                .getDeclaredConstructor();
        unquote.setAccessible(true);
        for (int i = 0; i < RULES.length; i++) {
            UserAgentTreeWalkerLexer lexer = new UserAgentTreeWalkerLexer(CharStreams.fromString(RULES[i]));
            UserAgentTreeWalkerParser parser = new UserAgentTreeWalkerParser(new CommonTokenStream(lexer));
            trees[i] = parser.matcherRequire();
            if (parser.getNumberOfSyntaxErrors() != 0) throw new AssertionError(RULES[i]);
            ((ParseTreeVisitor<?>)unquote.newInstance()).visit(trees[i]);
            actions[i] = new MatcherRequireAction(RULES[i], this);
            roots[i] = new Node(firstStep(trees[i]));
            trace(roots[i], "agent");
        }
        edges = trace.toArray(new Edge[0]);
        scratch = new String[edges.length];
        parents = visits.toArray(new StepDownContext[0]);
        ranges = new NumberRangeList[parents.length];
    }

    // A separate parse tree isolates this change to the unmodified Yauaa walker.
    void materializeTokenNames() {
        for (Node n : roots) {
            while (n.step != null) {
                ((WritableToken)n.step.name).setText(n.name);
                n = n.next;
            }
        }
    }

    // Only the two observed path shapes are modeled. Keep the loop common to all dispatch cases.
    int mode;
    void walk(Node n, String prefix) {
        if (mode == 1 || mode == 2) {
            Handler h = mode == 1 ? DISPATCH.get(n.context.getClass()) : n.handler;
            if (h != null) h.visit(this, n, prefix);
            else output[pos++] = prefix;
        } else if (n.step != null) down(n, prefix);
        else if (n.context instanceof StepEqualsValueContext) equal(n, prefix);
        else output[pos++] = prefix;
    }

    void equal(Node n, String prefix) {
        output[pos++] = prefix + "=\"" + ((StepEqualsValueContext)n.context).value.getText() + "\"";
    }

    void down(Node n, String prefix) {
        NumberRangeList range = mode >= 5 ? n.range : NumberRangeVisitor.getList(n.step.numberRange());
        for (int i : range) {
            String path;
            if (mode == 7) path = prefix.concat(n.suffix[i]);
            else {
                String name = mode == 4 || mode == 6 ? n.name : n.step.name.getText();
                path = prefix + '.' + "(" + i + ")" + name;
            }
            walk(n.next, path);
        }
    }

    final StringBuilder builder = new StringBuilder(128);
    void buffer(Node n) {
        if (n.step == null) {
            if (n.context instanceof StepEqualsValueContext)
                builder.append("=\"").append(((StepEqualsValueContext)n.context).value.getText()).append('"');
            output[pos++] = builder.toString();
            return;
        }
        int mark = builder.length();
        for (int i : n.range) {
            builder.append(n.suffix[i]);
            buffer(n.next);
            builder.setLength(mark);
        }
    }

    void expand() throws Exception {
        pos = 0;
        for (int i = 0; i < 2; i++) {
            if (mode == 0) calculate.invoke(null, actions[i], "agent", trees[i]);
            else if (mode == 8) {
                builder.setLength(0);
                builder.append("agent");
                buffer(roots[i]);
            } else walk(roots[i], "agent");
            if (pos != (i == 0 ? 400 : KEYS)) throw new AssertionError(pos);
        }
    }

    static final class Edge {
        Node node;
        String prefix;
        int number;
    }
    final List<Edge> trace = new ArrayList<>();
    final List<StepDownContext> visits = new ArrayList<>();
    final StepDownContext[] parents;
    final NumberRangeList[] ranges;
    final Edge[] edges;
    final String[] scratch;
    void trace(Node n, String prefix) {
        if (n.step == null) return;
        visits.add(n.step);
        for (int number : n.range) {
            Edge e = new Edge();
            e.node = n;
            e.prefix = prefix;
            e.number = number;
            trace.add(e);
            trace(n.next, prefix.concat(n.suffix[number]));
        }
    }

    // Same chain and arithmetic. No string allocation or map access in the recursion control.
    static int recursive(Node n, int value) {
        if (n.step == null) return value;
        return recursive(n.next, 31 * value + n.name.length());
    }
    static int loop(Node n, int value) {
        while (n.step != null) {
            value = 31 * value + n.name.length();
            n = n.next;
        }
        return value;
    }

    int batch() throws Exception {
        if (mode < 9) {
            expand();
            return output[0].length() + output[KEYS - 1].length();
        }
        if (mode == 15) {
            for (int i = 0; i < parents.length; i++)
                ranges[i] = NumberRangeVisitor.getList(parents[i].numberRange());
            return ranges[0].size();
        }
        int checksum = 1;
        for (int i = 0; i < edges.length; i++) {
            Edge e = edges[i];
            switch (mode) {
                case 9: scratch[i] = e.node.step.name.getText(); break;
                case 10: scratch[i] = e.prefix + '.' + "(" + e.number + ")" + e.node.name; break;
                case 11: scratch[i] = e.prefix.concat(e.node.suffix[e.number]); break;
                case 12: scratch[i] = output[i % KEYS].toLowerCase(Locale.ROOT); break;
                case 13: checksum += loop(e.node, i); break;
                case 14: checksum += recursive(e.node, i); break;
                default: throw new AssertionError(mode);
            }
        }
        return checksum;
    }

    public static void main(String[] args) throws Exception {
        PathNs original = new PathNs();
        PathNs cached = new PathNs();
        cached.materializeTokenNames();
        original.expand();
        String[] expected = original.output.clone();
        int n = original.edges.length;
        int chainSteps = 0;
        for (Edge edge : original.edges)
            for (Node node = edge.node; node.step != null; node = node.next) chainSteps++;
        int[] checks = new int[CASES.length];
        // Warm all branches before collecting samples. Rotate to distribute GC pauses.
        for (int r = -14; r < 9; r++) {
            for (int offset = 0; offset < CASES.length; offset++) {
                int t = (offset + r + CASES.length) % CASES.length;
                PathNs bench = t == 16 ? cached : original;
                bench.mode = t == 16 ? 0 : t;
                boolean expansion = bench.mode < 9;
                int repeats = expansion ? BATCH : 12;
                int count = repeats * (expansion ? KEYS : t == 15 ? bench.parents.length
                        : t < 13 ? n : chainSteps);
                int sum = 0;
                long start = System.nanoTime();
                for (int b = 0; b < repeats; b++) sum += bench.batch();
                long ns = System.nanoTime() - start;
                sink = sum;
                if (expansion && !Arrays.equals(expected, bench.output)) throw new AssertionError(CASES[t]);
                int check = expansion ? Arrays.hashCode(bench.output)
                        : t == 15 ? Arrays.hashCode(bench.ranges)
                        : t < 13 ? Arrays.hashCode(bench.scratch) : sum;
                if (r == -14) checks[t] = check;
                if (checks[t] != check) throw new AssertionError("Unstable output");
                if (r >= 0) System.out.println(CASES[t] + " " + r + " " + ns + " " + count + " " + check);
            }
        }
        if (checks[10] != checks[11] || checks[13] != checks[14]) throw new AssertionError("Mismatch");
    }
}
