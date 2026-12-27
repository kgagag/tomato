import java.util.LinkedHashSet;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import nl.basjes.parse.useragent.analyze.MatcherAction;

/** Batch the three operations in Yauaa 7.32.0's informMeAbout, preserving registration order. */
public final class IndexProbe {
    private static final int REGISTRATIONS = 292429;
    private static final MatcherAction[] actions = new MatcherAction[REGISTRATIONS];
    private static final String[] paths = new String[REGISTRATIONS];
    private static int size;
    public static Map<String, Set<MatcherAction>> index;
    private static final String[] groups = {"paths0to1", "paths2to9", "paths10to99",
                                            "paths100to999", "paths1000plus"};
    private static final int[] roots = new int[groups.length];
    private static final int[] registrations = new int[groups.length];
    private static final long[] elapsed = new long[groups.length];
    private static int previous;

    public static void capture(MatcherAction action, String path) {
        actions[size] = action;
        paths[size++] = path;
    }

    // Called after the outer timer stops. Count actual writes, including prefix keys.
    static void finishPath(long ns) {
        int n = size - previous;
        previous = size;
        int group = n < 2 ? 0 : n < 10 ? 1 : n < 100 ? 2 : n < 1000 ? 3 : 4;
        roots[group]++;
        registrations[group] += n;
        elapsed[group] += ns;
    }

    @SuppressWarnings("unchecked")
    static void register() {
        if (size != REGISTRATIONS || previous != size || !index.isEmpty())
            throw new AssertionError("Invalid capture");
        Set<MatcherAction>[] targets = (Set<MatcherAction>[]) new Set<?>[size];

        long start = System.nanoTime();
        for (int i = 0; i < size; i++) paths[i] = paths[i].toLowerCase(Locale.ROOT);
        long normalized = System.nanoTime();
        for (int i = 0; i < size; i++) {
            targets[i] = index.computeIfAbsent(paths[i], k -> new LinkedHashSet<>());
        }
        long mapped = System.nanoTime();
        for (int i = 0; i < size; i++) targets[i].add(actions[i]);
        long added = System.nanoTime();

        PhaseProbe.report("lowerCase", normalized - start, size);
        PhaseProbe.report("computeIfAbsent", mapped - normalized, size);
        PhaseProbe.report("setAdd", added - mapped, size);
        for (int i = 0; i < groups.length; i++) {
            System.out.println("GROUP " + groups[i] + " " + elapsed[i] + " " + roots[i] + " " + registrations[i]);
        }
    }

    static void verify() {
        if (index.size() != 197922) throw new AssertionError("Wrong key count");
        // Compare the ordered keys and each key's ordered expressions to the control.
        long fingerprint = 1;
        int count = 0;
        for (Map.Entry<String, Set<MatcherAction>> entry : index.entrySet()) {
            fingerprint = 31 * fingerprint + entry.getKey().hashCode();
            fingerprint = 31 * fingerprint + entry.getValue().size();
            for (MatcherAction action : entry.getValue()) {
                fingerprint = 31 * fingerprint + action.getMatchExpression().hashCode();
                count++;
            }
        }
        System.out.println("INDEX " + index.size() + " " + count + " " + fingerprint);
    }
}
