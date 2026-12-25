package probe;

import java.io.DataInputStream;
import java.io.File;
import java.io.FileInputStream;
import java.lang.reflect.Array;
import java.net.URL;
import java.net.URLClassLoader;

public class LoaderProbe {
    public interface Shared {
        Plugin exchange(Plugin value);
    }
    public interface Service {
        int value();
        boolean accepts(Object o);
        Object copy(Object o);
        Object array();
        Class<?> owner();
        int lambda();
        RuntimeException failure();
        boolean local(RuntimeException cause);
        boolean denied();
        boolean conflict();
        boolean missing();
        Class<?> byName() throws Exception;
    }

    public static int initialized;
    public static ClassLoader failing;
    static int packageValue = 5;
    public static Plugin fromParent() { return null; }
    static void check(boolean ok, String label) {
        if (!ok) throw new AssertionError(label);
    }

    static class Child extends ClassLoader {
        final File dir;
        final boolean childFirst;
        Child(File dir, boolean childFirst) {
            this.dir = dir;
            this.childFirst = childFirst;
        }
        Class<?> direct(byte[] data) {
            java.nio.ByteBuffer buf = java.nio.ByteBuffer.allocateDirect(data.length + 4);
            buf.position(4);
            buf.put(data);
            buf.flip();
            buf.position(4);
            return defineClass(null, buf, null);
        }
        Class<?> loaded(String name) { return findLoadedClass(name); }
        protected synchronized Class<?> loadClass(String name, boolean resolve)
                throws ClassNotFoundException {
            if (name.equals("probe.Plugin$Unavailable")) throw new ClassNotFoundException(name);
            if (!childFirst || !name.startsWith("probe.Plugin")) {
                return super.loadClass(name, resolve);
            }
            Class<?> c = findLoadedClass(name);
            if (c == null) c = findClass(name);
            if (resolve) resolveClass(c);
            return c;
        }
        protected Class<?> findClass(String name) throws ClassNotFoundException {
            File file = new File(dir, name.replace('.', '/') + ".class");
            try (DataInputStream in = new DataInputStream(new FileInputStream(file))) {
                byte[] data = new byte[(int) file.length()];
                in.readFully(data);
                System.gc();
                return defineClass(name, data, 0, data.length);
            } catch (java.io.IOException e) {
                throw new ClassNotFoundException(name, e);
            }
        }
    }

    public static void main(String[] args) throws Exception {
        File dir = new File(args[0]);
        String name = "probe.Plugin";
        Child parentFirst = new Child(dir, false);
        Child a = new Child(dir, true);
        Child b = new Child(dir, true);
        Class<?> parent = Class.forName(name, false, LoaderProbe.class.getClassLoader());
        check(Class.forName(name, false, parentFirst) == parent, "parent-first");
        check(parentFirst.loaded(name) == parent, "initiating loader");
        check(Class.forName("java.lang.String", false, a) == String.class, "bootstrap");
        try {
            Class.forName(name, false, null);
            throw new AssertionError("bootstrap saw application");
        } catch (ClassNotFoundException expected) {}
        Class<?> ca = Class.forName(name, false, a);
        check(b.loaded(name) == null && a.loaded(name) == ca, "sibling visibility");
        Class<?> cb = Class.forName(name, false, b);
        check(ca != cb && ca != parent && cb != parent && ca.getName().equals(cb.getName()), "identity");
        check(ca.getClassLoader() == a && cb.getClassLoader() == b, "defining loader");
        check(Class.forName(name, false, a) == ca && initialized == 0, "lazy initialization");
        try {
            a.findClass(name);
            throw new AssertionError("accepted duplicate");
        } catch (LinkageError expected) {
            check(expected.getClass() == LinkageError.class, "duplicate error");
        }
        System.out.println("tomato/test/LoaderDelegation passed");

        Service x = (Service) ca.newInstance();
        check(initialized == 1 && x.getClass() == ca && x.owner() == ca, "new/ldc");
        Service y = (Service) cb.newInstance();
        Service p = (Service) parent.newInstance();
        check(initialized == 3 && ca.getSuperclass() != cb.getSuperclass(), "superclass identity");
        check(ca.getField("self").getType() == ca, "field type");
        check(ca.getMethod("echo", ca).getReturnType() == ca, "method type");
        check(ca.getMethod("echo", ca).invoke(x, x) == x, "reflective call");
        try {
            ca.getMethod("echo", ca).invoke(x, y);
            throw new AssertionError("reflective argument");
        } catch (IllegalArgumentException expected) {}
        ca.getField("counter").setInt(null, 41);
        check(cb.getField("counter").getInt(null) == 7 && parent.getField("counter").getInt(null) == 1, "static field");
        check(ca.isInstance(x) && !ca.isInstance(y) && !ca.isAssignableFrom(cb), "reflective type");
        check(Service.class.isAssignableFrom(cb) && !parent.isAssignableFrom(cb), "shared interface");
        try {
            x.copy(y);
            throw new AssertionError("checkcast");
        } catch (ClassCastException expected) {}
        for (int i = 0; i < 4000; i++) {
            check(x.value() == 42 && y.value() == 8 && p.value() == 2, "virtual and static dispatch");
            check(x.accepts(x) && !x.accepts(y) && !p.accepts(x), "instanceof");
            check(x.copy(x) == x && x.owner() == ca && y.owner() == cb, "cast and class literal");
        }
        check(x.lambda() == 42 && y.lambda() == 8, "lambda");
        System.out.println("tomato/test/LoaderIsolation passed");

        check(x.byName() == ca && y.byName() == cb, "caller loader");
        check(x.local(x.failure()) && !x.local(y.failure()), "catch type");
        check(x.denied() && !p.denied(), "runtime package");
        check(x.conflict() && !p.conflict(), "method signature loader constraint");
        check(x.missing(), "missing dependency cause");
        try {
            Class.forName("probe.Plugin$BadOverride", true, a);
            throw new AssertionError("accepted conflicting override");
        } catch (LinkageError expected) {
            check(expected.getClass() == LinkageError.class, "override error");
        }
        System.out.println("tomato/test/LoaderLinkage passed");

        failing = a;
        String broken = "probe.Plugin$Conditional";
        Class<?> before = Class.forName(broken, false, a);
        try {
            Class.forName(broken, true, a);
            throw new AssertionError("missing initialization failure");
        } catch (ExceptionInInitializerError expected) {}
        try {
            Class.forName(broken, true, a);
            throw new AssertionError("repeated broken initialization");
        } catch (NoClassDefFoundError expected) {}
        check(Class.forName(broken, true, b) != before, "failed initialization leaked to sibling");
        System.out.println("tomato/test/LoaderInitialization passed");

        Class<?>[] results = new Class<?>[6];
        Child shared = new Child(dir, true);
        Thread[] threads = new Thread[results.length];
        for (int i = 0; i < threads.length; i++) {
            final int index = i;
            threads[i] = new Thread(() -> {
                try {
                    results[index] = Class.forName(name, true, shared);
                } catch (Exception e) {
                    throw new AssertionError(e);
                }
            });
            threads[i].start();
        }
        for (Thread t : threads) t.join();
        check(initialized == 4 && results[0] != null && results[0].getClassLoader() == shared, "concurrent initialization");
        for (Class<?> c : results) check(c == results[0], "concurrent identity");
        System.out.println("tomato/test/LoaderConcurrent passed");

        Object[] array = (Object[]) x.array();
        Object[] other = (Object[]) Array.newInstance(cb, 2);
        array[0] = x;
        other[0] = y;
        check(array.getClass().getClassLoader() == a && array.getClass().getComponentType() == ca, "component");
        check(array.getClass() == Class.forName("[Lprobe.Plugin;", false, a), "array forName");
        check(!array.getClass().isInstance(other) && !other.getClass().isAssignableFrom(array.getClass()), "array type");
        check(Array.newInstance(ca, 2, 3).getClass() == Class.forName("[[Lprobe.Plugin;", false, a), "multiarray");
        try {
            array[1] = y;
            throw new AssertionError("aastore");
        } catch (ArrayStoreException expected) {}
        try {
            System.arraycopy(array, 0, other, 1, 1);
            throw new AssertionError("arraycopy");
        } catch (ArrayStoreException expected) {}
        System.out.println("tomato/test/LoaderArrays passed");

        File file = new File(dir, "probe/Plugin.class");
        try (DataInputStream in = new DataInputStream(new FileInputStream(file))) {
            byte[] data = new byte[(int) file.length()];
            in.readFully(data);
            Child loader = new Child(dir, true);
            Class<?> c = loader.direct(data);
            check(c.getClassLoader() == loader && c.getName().equals(name), "direct buffer");
        }
        System.out.println("tomato/test/LoaderDirectBuffer passed");

        try (URLClassLoader urls = new URLClassLoader(new URL[]{new File(args[1]).toURI().toURL()}, null)) {
            Class<?> c = Class.forName("probe.Library", true, urls);
            check(c.getClassLoader() == urls && c.getMethod("answer").invoke(null).equals(42), "jar loader");
            check(c.getProtectionDomain().getCodeSource().getLocation().equals(urls.getURLs()[0]), "code source");
            try {
                Class.forName(name, false, urls);
                throw new AssertionError("null parent saw app");
            } catch (ClassNotFoundException expected) {}
        }
        System.out.println("tomato/test/LoaderJar passed");
    }
}
