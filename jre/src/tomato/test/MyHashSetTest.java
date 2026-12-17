package tomato.test;

public class MyHashSetTest {

    // 基础功能测试 - 测试重复元素
    public int testDuplicateElements() {
        MyHashSet<String> set = new MyHashSet<>();
        set.add("aaa");
        set.add("aaa");
        set.add("aaa");
        set.add("aaa");
        set.add("aaa");

        if (set.contains("aaa") && set.size() == 1) {
            return Result.SUCCESS;
        } else {
            return Result.FAILED;
        }
    }

    // 测试不同元素
    public int testDifferentElements() {
        MyHashSet<String> set = new MyHashSet<>();
        set.add("aaa");
        set.add("bbb");
        set.add("ccc");
        set.add("ddd");
        set.add("eee");

        if (set.size() == 5 && 
            set.contains("aaa") && 
            set.contains("bbb") && 
            set.contains("ccc") && 
            set.contains("ddd") && 
            set.contains("eee")) {
            return Result.SUCCESS;
        } else {
            return Result.FAILED;
        }
    }

    // 测试删除功能
    public int testRemoveElement() {
        MyHashSet<String> set = new MyHashSet<>();
        set.add("aaa");
        set.add("bbb");
        set.add("ccc");

        boolean removed = set.remove("bbb");

        if (removed && set.size() == 2 && !set.contains("bbb")) {
            return Result.SUCCESS;
        } else {
            return Result.FAILED;
        }
    }

    // 测试空集合
    public int testEmptySet() {
        MyHashSet<String> set = new MyHashSet<>();

        if (set.size() == 0 && set.isEmpty()) {
            return Result.SUCCESS;
        } else {
            return Result.FAILED;
        }
    }

    // 测试清空功能
    public int testClearSet() {
        MyHashSet<String> set = new MyHashSet<>();
        set.add("aaa");
        set.add("bbb");
        set.add("ccc");

        set.clear();

        if (set.size() == 0 && set.isEmpty()) {
            return Result.SUCCESS;
        } else {
            return Result.FAILED;
        }
    }

    // 测试扩容功能
    public int testResize() {
        MyHashSet<Integer> set = new MyHashSet<>(4, 0.75f); // 小容量测试扩容

        // 添加4个元素，应该触发扩容
        for (int i = 0; i < 4; i++) {
            set.add(i * 10);

        }

        if (set.size() == 4) {
            return Result.SUCCESS;
        } else {
            return Result.FAILED;
        }
    }

    // 测试迭代器
    public int testIterator() {
        MyHashSet<String> set = new MyHashSet<>();
        set.add("apple");
        set.add("banana");
        set.add("cherry");

        int count = 0;
        for (String fruit : set) {

            count++;
        }

        if (count == 3) {
            return Result.SUCCESS;
        } else {
            return Result.FAILED;
        }
    }

    public int testToArray() {
        MyHashSet<String> set = new MyHashSet<>();
        Object[] empty = set.toArray();
        if (empty.length != 0) return Result.FAILED;
        set.add("first");
        set.add("second");
        set.add("third");

        Object[] array = set.toArray();
        int seen = 0;
        for (Object item : array) {
            if ("first".equals(item)) seen |= 1;
            if ("second".equals(item)) seen |= 2;
            if ("third".equals(item)) seen |= 4;
        }
        return array.length == 3 && seen == 7 ? Result.SUCCESS : Result.FAILED;
    }

    // 综合测试 - 模拟原格式
    public int testOriginalFormat() {
        MyHashSet<String> set = new MyHashSet<>();
        set.add("aaa");
        set.add("aaa");
        set.add("aaa");
        set.add("aaa");
        set.add("aaa");

        if (set.contains("aaa")) {
            return Result.SUCCESS;
        } else {
            return Result.FAILED;
        }
    }

    // 运行所有测试
    public int test() {
        MyHashSetTest tester = new MyHashSetTest();

        int[] results = new int[9];

        results[0] = tester.testOriginalFormat();
        results[1] = tester.testDuplicateElements();
        results[2] = tester.testDifferentElements();
        results[3] = tester.testRemoveElement();
        results[4] = tester.testEmptySet();
        results[5] = tester.testClearSet();
        results[6] = tester.testResize();
        results[7] = tester.testIterator();
        results[8] = tester.testToArray();

        int status = Result.SUCCESS;
        for (int result : results) {
            if (Result.report("MyHashSetTest", result) != Result.SUCCESS) status = Result.FAILED;
        }
        return status;
    }
}
