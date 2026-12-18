package tomato.test;

public class ArrayStoreTest {
    public static int test() {
        Object[] words = new String[]{"before"};
        try {
            words[0] = new Object();
            return Result.FAILED;
        } catch (ArrayStoreException expected) {
            if (!"before".equals(words[0])) return Result.FAILED;
        }
        try {
            words[1] = new Object();
            return Result.FAILED;
        } catch (ArrayIndexOutOfBoundsException expected) {
            words[0] = null;
            return words[0] == null ? Result.SUCCESS : Result.FAILED;
        }
    }

    static class Item {}
    static class SpecialItem extends Item {}

    public static int testComponentType() {
        Object[] early = new Item[1];
        Item item = new Item();
        Object[] late = new Item[1];
        for (Object[] array : new Object[][]{early, late}) {
            array[0] = item;
            if (array[0] != item) return Result.FAILED;
            SpecialItem child = new SpecialItem();
            array[0] = child;
            try {
                array[0] = new Object();
                return Result.FAILED;
            } catch (ArrayStoreException expected) {
                if (array[0] != child) return Result.FAILED;
            }
        }
        return Result.SUCCESS;
    }

    public static void main(String[] args) {
        Result.check("ArrayStoreTest", test());
        Result.check("ArrayStoreTest", testComponentType(), "testComponentType");
    }
}
