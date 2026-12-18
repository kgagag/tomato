package client;

import api.Library;

public class AccessProbe {
    static class Child extends Library {
        @Override public int read() { return 9; }
        @Override public int compute() { return 11; }
        @Override public int removed() { return 10; }
    }

    static class Subclass extends Library {
        static int readGuarded(Library obj) { return obj.guarded; }
    }

    // Each call site still refers to the old public API.
    static int access(int operation, Library obj) {
        switch (operation) {
            case 0: return obj.secret;
            case 1: obj.local = 5; break;
            case 2: return obj.guarded;
            case 3: return Library.global;
            case 4: Library.global = 5; break;
            case 5: obj.fixed = 5; break;
            case 6: Library.limit = 5; break;
            case 7: return obj.read();
            case 8: return obj.compute();
            case 9: return obj.count();
            case 10: return Library.run();
            case 11: return obj.removed();
            case 12: new Library.Hidden(); break;
            case 13: return Library.Lazy.value;
            case 14: Library.Lazy.call(); break;
        }
        return 0;
    }

    public static void main(String[] args) throws Exception {
        Library.Lazy missing = null;
        try {
            throw new AssertionError(missing.instance);
        } catch (NullPointerException e) {
            System.out.println("@@nullField=NullPointerException");
        }
        Library obj = new Child();
        try {
            throw new AssertionError(Subclass.readGuarded(obj));
        } catch (VerifyError e) {
            System.out.println("@@protectedReceiver=VerifyError");
        }
        try {
            throw new AssertionError(access(7, null));
        } catch (IllegalAccessError e) {
            System.out.println("@@nullPrivate=IllegalAccessError");
        }
        String[] cases = {"privateField", "packageField", "protectedField", "getstatic",
                "putstatic", "finalField", "finalStatic", "privateMethod", "packageMethod",
                "protectedMethod", "staticMethod", "removedMethod", "hiddenClass",
                "lazyField", "lazyMethod"};
        for (int i = 0; i < cases.length; i++) {
            try {
                int result = access(i, obj);
                throw new AssertionError(cases[i] + " allowed: " + result);
            } catch (IllegalAccessError e) {
                System.out.println("@@" + cases[i] + "=IllegalAccessError");
            } catch (NoSuchMethodError e) {
                System.out.println("@@" + cases[i] + "=NoSuchMethodError");
            }
        }
        java.lang.reflect.Method method = Library.class.getDeclaredMethod("compute");
        method.setAccessible(true);
        System.out.println("@@reflection=" + method.invoke(obj));
        System.out.println("@@fixed=" + obj.fixed);
        System.out.println("@@limit=" + Library.limit);
        System.out.println("@@initialized=" + Library.initialized);
    }
}
