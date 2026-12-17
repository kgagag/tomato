package tomato.test;

public class CharacterTest {
    public static int test() {
        int point = Character.toCodePoint((char) 0xd83d, (char) 0xde00);
        return Character.isDigit('7') && Character.isLetter('中') && Character.toUpperCase('a') == 'A'
                && Character.digit('f', 16) == 15 && point == 0x1f600 && Character.charCount(point) == 2
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        if (test() != Result.SUCCESS) throw new AssertionError();
    }
}
