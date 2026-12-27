import nl.basjes.parse.useragent.UserAgent;
import nl.basjes.parse.useragent.UserAgentAnalyzer;

/** Single-threaded stage probes for RuoYi's Yauaa configuration. */
public final class PhaseProbe {
    private static final String[] NAMES = {
        "resources", "yamlDocument", "compose", "matcherBuild",
        "expression", "evaluator", "informPath", "fetchMoreTokens", "informMeAbout"
    };
    private static final long[] starts = new long[NAMES.length];
    private static final long[] totals = new long[NAMES.length];
    private static final int[] counts = new int[NAMES.length];
    private static boolean groupPaths;

    public static void start(int id) {
        starts[id] = System.nanoTime();
    }

    public static void stop(int id) {
        long elapsed = System.nanoTime() - starts[id];
        totals[id] += elapsed;
        counts[id]++;
        if (id == 6 && groupPaths) IndexProbe.finishPath(elapsed);
    }

    static void report(String phase, long ns, int count) {
        if (ns <= 0 || count <= 0) throw new AssertionError(phase);
        System.out.println("PHASE " + phase + " " + ns + " " + count);
    }

    public static void main(String[] args) {
        String mode = args[0];
        groupPaths = "index".equals(mode);
        UserAgentAnalyzer analyzer = UserAgentAnalyzer.newBuilder().hideMatcherLoadStats()
                .withCache(5000).showMinimalVersion()
                .withField(UserAgent.AGENT_NAME_VERSION)
                .withField(UserAgent.OPERATING_SYSTEM_NAME_VERSION).build();
        if ("rules".equals(mode)) {
            if (counts[1] != 119 || counts[2] != counts[1])
                throw new AssertionError("Unexpected YAML count");
            report(NAMES[0], totals[0], counts[0]);
            report(NAMES[2], totals[2], counts[2]);
            report("yamlToConfig", totals[1] - totals[2], counts[1]);
            report(NAMES[3], totals[3], counts[3]);
            return;
        }
        if (counts[4] != 0) throw new AssertionError("Unexpected eager initialization");
        long start = System.nanoTime();
        analyzer.initializeMatchers();
        long init = System.nanoTime() - start;
        if ("index".equals(mode) || "pathControl".equals(mode)) {
            if (counts[6] != 4888) throw new AssertionError("Wrong path count");
            if ("index".equals(mode)) {
                report("expandAndCapture", totals[6], counts[6]);
                IndexProbe.register();
            } else {
                report("pathControl", totals[6], counts[6]);
            }
            IndexProbe.verify();
            return;
        }
        if ("matchers".equals(mode)) {
            if (counts[4] != counts[5]) throw new AssertionError("Incomplete expressions");
            for (int i = 4; i <= 6; i++) report(NAMES[i], totals[i], counts[i]);
            report("initOther", init - totals[4] - totals[5] - totals[6], 1);
            return;
        }
        if ("detail".equals(mode)) {
            // Parent durations include the nested probes. Compare to rules and matchers
            // before attributing time to these much more frequent calls.
            report("composeWithProbe", totals[2], counts[2]);
            report(NAMES[7], totals[7], counts[7]);
            report("pathWithProbe", totals[6], counts[6]);
            report(NAMES[8], totals[8], counts[8]);
            return;
        }
        if (!"parse".equals(mode)) throw new IllegalArgumentException(mode);
        // Unmodified library. Keep this control separate from the first UA timing.
        String chrome = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 "
                + "Chrome/121.0.0.0 Safari/537.36";
        String firefox = "Mozilla/5.0 (X11; Linux x86_64; rv:122.0) Gecko/20100101 Firefox/122.0";
        start = System.nanoTime();
        UserAgent first = analyzer.parse(chrome);
        long firstNs = System.nanoTime() - start;
        start = System.nanoTime();
        UserAgent second = analyzer.parse(firefox);
        long secondNs = System.nanoTime() - start;
        if (!"Chrome 121".equals(first.getValue(UserAgent.AGENT_NAME_VERSION))
                || !"Mac OS 10.15.7".equals(first.getValue(UserAgent.OPERATING_SYSTEM_NAME_VERSION))
                || !"Firefox 122.0".equals(second.getValue(UserAgent.AGENT_NAME_VERSION)))
            throw new AssertionError("Wrong browser or OS");
        for (int i = 0; i < 2000; i++) analyzer.parse((i & 1) == 0 ? chrome : firefox);
        int hits = 20000;
        int correct = 0;
        start = System.nanoTime();
        for (int i = 0; i < hits; i++) {
            boolean even = (i & 1) == 0;
            if (analyzer.parse(even ? chrome : firefox) == (even ? first : second)) correct++;
        }
        long hitNs = System.nanoTime() - start;
        if (correct != hits) throw new AssertionError("Unexpected cache miss");
        report("initControl", init, 1);
        report("firstChrome", firstNs, 1);
        report("nextFirefox", secondNs, 1);
        report("cacheHit", hitNs, hits);
    }
}
