// Keep the calculation identical and change only where the addend comes from.
public class AccessCost {
    int field;

    int get() { return field; }

    static int local(int n) {
        int sum = 1;
        for (int i = 0; i < 2000; i++) sum = sum * 31 + n;
        return sum;
    }

    static int field(AccessCost o) {
        int sum = 1;
        for (int i = 0; i < 2000; i++) sum = sum * 31 + o.field;
        return sum;
    }

    static int getter(AccessCost o) {
        int sum = 1;
        for (int i = 0; i < 2000; i++) sum = sum * 31 + o.get();
        return sum;
    }

    static int array(int[] a) {
        int sum = 1;
        for (int i = 0; i < 2000; i++) sum = sum * 31 + a[0];
        return sum;
    }

    public static void main(String[] args) {
        if (args.length == 0) return;
        AccessCost obj = new AccessCost();
        obj.field = args.length + 6;
        int[] a = {obj.field};
        int v = obj.field;
        Compare.measure("local", () -> local(v));
        Compare.measure("field", () -> field(obj));
        Compare.measure("getter", () -> getter(obj));
        Compare.measure("array", () -> array(a));
    }
}
