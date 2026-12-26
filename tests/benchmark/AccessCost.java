// The first four cases change only where the addend comes from.
public class AccessCost {
    int field;
    volatile int shared;
    long total;
    float fraction;
    double balance;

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

    int write() {
        for (int i = 0; i < 2000; i++) field = i;
        return field;
    }

    int update() {
        field = 1;
        for (int i = 0; i < 2000; i++) field = field * 31 + i;
        return field;
    }

    int updateVolatile() {
        shared = 1;
        for (int i = 0; i < 2000; i++) shared = shared * 31 + i;
        return shared;
    }

    int mixed() {
        field = 1;
        total = 2;
        fraction = 0.5f;
        balance = -1;
        for (int i = 0; i < 2000; i++) {
            field += i;
            total += field;
            fraction += 0.25f;
            balance += fraction;
        }
        return field + (int) total + (int) fraction + (int) balance;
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
        Compare.measure("field_write", obj::write);
        Compare.measure("field_update", obj::update);
        Compare.measure("volatile_update", obj::updateVolatile);
        Compare.measure("mixed_fields", obj::mixed);
    }
}
