package tomato.test.dispatch;

public class PackageBase {
    int value() { return 1; }
    public int read() { return value(); }

    private int hidden() { return 9; }
    public int readPrivate() { return hidden(); }

    protected int number = 6;
    protected int twice() { return 2 * number; }

    public static class Local extends PackageBase {
        @Override int value() { return 3; }
    }

    public static class Visible extends PackageBase {
        @Override public int value() { return 4; }
    }
}
