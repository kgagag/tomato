package tomato.test;

import java.util.Random;

public class RandomGaussianTest {
    public static int test() {
        Random r = new Random(42);
        double first = r.nextGaussian();
        r.setSeed(42);
        return first == r.nextGaussian() && Math.abs(first - 1.1419053154730547) < 1e-12
                && Math.abs(r.nextGaussian() - 0.9194079489827879) < 1e-12
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
