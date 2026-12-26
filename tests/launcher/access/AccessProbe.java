package client;

import api.Library;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;

public class AccessProbe {
    static class Child extends Library {
        @Override public int read() { return 9; }
        @Override public int compute() { return 11; }
        @Override public int removed() { return 10; }
    }

    static class Subclass extends Library {
        static int readGuarded(Library obj) { return obj.guarded; }
    }

    static class Reabstracted implements Library.Refined {}
    static class Conflict implements Library.Base, Library.Other {}

    static void checkDefault(Method method, Object receiver, String name) throws Exception {
        try {
            throw new AssertionError(method.invoke(receiver));
        } catch (InvocationTargetException e) {
            System.out.println("@@" + name + "=" + e.getCause().getClass().getName());
        }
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
            case 15: new Library.AbstractTarget(); break;
            case 16: new Library.InterfaceTarget(); break;
        }
        return 0;
    }

    static Object type(int operation, Object obj) {
        switch (operation) {
            case 0: return Library.Missing.class;
            case 1: return Library.Missing[].class;
            case 2: return new Library.Missing[0];
            case 3: return new Library.Missing[1][2];
            case 4: return (Library.Missing) obj;
            case 5: return obj instanceof Library.Missing;
            case 6: return new Library.Missing[-1];
            case 7: return new Library.Missing[-1][0];
            case 8: return Library.Hidden.class;
            case 9: return Library.Hidden[][].class;
            case 10: return new Library.Hidden[1];
            case 11: return new Library.Hidden[1][1];
            case 12: return (Library.Hidden) obj;
            case 13: return obj instanceof Library.Hidden;
            case 14: return (Library.Hidden[]) obj;
            case 15: return obj instanceof Library.Missing[][];
            default: throw new AssertionError();
        }
    }

    static void checkResolution() {
        Library.FieldChild child = new Library.FieldChild();
        Library.FieldChild empty = null;
        String[] cases = {"getShadowed", "putShadowed", "getInterfaceOnly", "putInterfaceOnly",
                "nullShadowed", "nullRemovedMethod", "nullInheritedMethod"};
        for (int i = 0; i < cases.length; i++) {
            String result = "allowed";
            try {
                switch (i) {
                    case 0: result = String.valueOf(child.value); break;
                    case 1: child.value = 42; break;
                    case 2: result = String.valueOf(child.only); break;
                    case 3: child.only = 42; break;
                    case 4: result = String.valueOf(empty.value); break;
                    case 5: access(11, null); break;
                    case 6: empty.stillHere(); break;
                }
            } catch (LinkageError | NullPointerException e) {
                result = e.getClass().getName();
            }
            System.out.println("@@" + cases[i] + "=" + result);
        }
        System.out.println("@@parentAfterWrite=" + ((Library.FieldParent) child).value);
        System.out.println("@@differentDescriptor=" + child.ordinary);
        System.out.println("@@inheritedMethod=" + child.stillHere());
    }

    public static void main(String[] args) throws Exception {
        Method value = Library.Base.class.getMethod("value");
        checkDefault(value, new Reabstracted(), "abstractDefault");
        checkDefault(value, new Conflict(), "conflictingDefaults");
        checkResolution();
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
                "lazyField", "lazyMethod", "newAbstract", "newInterface"};
        for (int i = 0; i < cases.length; i++) {
            try {
                int result = access(i, obj);
                throw new AssertionError(cases[i] + " allowed: " + result);
            } catch (IllegalAccessError e) {
                System.out.println("@@" + cases[i] + "=IllegalAccessError");
            } catch (NoSuchMethodError e) {
                System.out.println("@@" + cases[i] + "=NoSuchMethodError");
            } catch (InstantiationError e) {
                System.out.println("@@" + cases[i] + "=InstantiationError");
            }
        }
        String[] types = {"missingLiteral", "missingArrayLiteral", "missingArray", "missingMulti",
                "missingCast", "missingInstanceof", "missingNegative", "missingNegativeMulti",
                "hiddenLiteral", "hiddenArrayLiteral", "hiddenArray", "hiddenMulti",
                "hiddenCast", "hiddenInstanceof", "hiddenArrayCast", "missingArrayInstanceof"};
        for (int i = 0; i < types.length; i++) {
            try {
                type(i, obj);
                throw new AssertionError(types[i]);
            } catch (NoClassDefFoundError | IllegalAccessError e) {
                System.out.println("@@" + types[i] + "=" + e.getClass().getName());
            }
        }
        System.out.println("@@nullCast=" + (type(4, null) == null));
        System.out.println("@@nullInstanceof=" + type(5, null));
        System.out.println("@@lazyArray=" + (new Library.Lazy[1].getClass() == Library.Lazy[].class));
        Method method = Library.class.getDeclaredMethod("compute");
        method.setAccessible(true);
        System.out.println("@@reflection=" + method.invoke(obj));
        System.out.println("@@fixed=" + obj.fixed);
        System.out.println("@@limit=" + Library.limit);
        System.out.println("@@initialized=" + Library.initialized);
    }
}
