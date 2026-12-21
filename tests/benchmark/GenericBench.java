// Reuse the correctness probes to measure calls to user code without JDK collections or strings.
public class GenericBench {
    public static void main(String[] args) {
        if (args.length == 0) return;
        GenericProbe.Index index = new GenericProbe.Index();
        for (int i = 0; i < 12; i++) {
            index.heads[i & 3] = new GenericProbe.Cell(i, index.heads[i & 3]);
        }
        int[] keys = new int[4096];
        for (int i = 0; i < keys.length; i++) keys[i] = i & 15;
        Compare.measure("find4096", () -> GenericProbe.query(index, keys));

        GenericProbe.Buffer buffer = new GenericProbe.Buffer();
        Compare.measure("put256", () -> {
            buffer.used = 0;
            return GenericProbe.emit(buffer, 128);
        });

        GenericProbe.Scale scale = new GenericProbe.Scale();
        Compare.measure("apply4096", () -> {
            scale.updates = 0;
            scale.sum = 0;
            int result = 0;
            for (int i = 0; i < 4096; i++) result += GenericProbe.transform(scale, i, 3);
            return result + (int) scale.sum;
        });
    }
}
