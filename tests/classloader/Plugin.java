package probe;

import java.util.function.IntSupplier;

class PluginBase {
    protected int add(int v) { return v + 1; }
}

public class Plugin extends PluginBase implements LoaderProbe.Service {
    public static int counter = 7;
    static { LoaderProbe.initialized++; }
    public Plugin self = this;
    public Plugin echo(Plugin arg) { return arg; }
    public int value() { return add(self.counter); }
    public boolean accepts(Object o) { return o instanceof Plugin; }
    public Object copy(Object o) { return echo((Plugin) o); }
    public Object array() { return new Plugin[2]; }
    public Class<?> owner() { return Plugin.class; }
    public Class<?> byName() throws Exception { return Class.forName("probe.Plugin"); }
    public static class BadOverride implements LoaderProbe.Shared {
        public Plugin exchange(Plugin value) { return value; }
    }
    static class Conditional {
        static {
            if (Conditional.class.getClassLoader() == LoaderProbe.failing) throw new IllegalStateException();
        }
    }
    static class Unavailable {}
    public boolean missing() {
        try { return new Unavailable() == null; }
        catch (NoClassDefFoundError error) { return error.getCause() instanceof ClassNotFoundException; }
    }
    static class Failure extends RuntimeException {}
    public RuntimeException failure() { return new Failure(); }
    public boolean local(RuntimeException cause) {
        try { throw cause; }
        catch (Failure own) { return true; }
        catch (RuntimeException other) { return false; }
    }
    public boolean denied() {
        try { return LoaderProbe.packageValue != 5; }
        catch (IllegalAccessError expected) { return true; }
    }
    public boolean conflict() {
        try { return LoaderProbe.fromParent() != null; }
        catch (LinkageError expected) { return expected.getClass() == LinkageError.class; }
    }
    public int lambda() {
        IntSupplier s = () -> value();
        return s.getAsInt();
    }
}
