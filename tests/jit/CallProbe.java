// Sparse switches keep both callees above the inline limit.
public class CallProbe {
    interface Reader {
        int[] read(long base, int divisor, int size);
    }

    static class Input implements Reader {
        int reads;

        public int[] read(long base, int divisor, int size) {
            reads++;
            switch (divisor) {
                case 10: case 20: case 30: case 40: case 50: case 60: case 70: case 80:
                case 90: case 100: case 110: case 120: case 130: case 140: case 150: case 160:
                case 170: case 180: case 190: case 200: case 210: case 220: case 230: case 240:
                case 250: case 260: case 270: case 280: case 290: case 300: case 310: case 320:
                case 330: case 340: case 350: case 360: case 370: case 380: case 390: case 400:
                case 410: case 420: case 430: case 440: case 450: case 460: case 470: case 480:
                    base++;
            }
            int[] result = new int[size];
            result[0] = (int) (base / divisor);
            return result;
        }
    }

    static int parse(Reader reader, int divisor, int size) {
        long base = 90;
        switch (size) {
            case 10: case 20: case 30: case 40: case 50: case 60: case 70: case 80:
            case 90: case 100: case 110: case 120: case 130: case 140: case 150: case 160:
            case 170: case 180: case 190: case 200: case 210: case 220: case 230: case 240:
            case 250: case 260: case 270: case 280: case 290: case 300: case 310: case 320:
            case 330: case 340: case 350: case 360: case 370: case 380: case 390: case 400:
            case 410: case 420: case 430: case 440: case 450: case 460: case 470: case 480:
                base += size;
        }
        return 17 + reader.read(base, divisor, size)[0];
    }

    static int outer(Reader reader, int divisor, int size) {
        return 23 + parse(reader, divisor, size);
    }

    public static synchronized void main(String[] args) {
        Input input = new Input();
        int total = 0;
        for (int i = 0; i < 6; i++) total += input.read(90, 3, 1)[0];
        for (int i = 0; i < 6; i++) total += parse(input, 3, 1);
        for (int i = 0; i < 6; i++) total += outer(input, 3, 1);
        if (args.length != 0) {
            try {
                total += outer(input, 0, 1);
            } catch (ArithmeticException e) {
                System.out.println("division by zero");
            }
            for (int i = 0; i < 300; i++) total += outer(input, 10, 8192);
        }
        System.out.println(input.reads);
        System.out.println(total);
    }
}
