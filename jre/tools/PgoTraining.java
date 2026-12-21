import java.util.HashMap;

// 独立于计时基准，覆盖整数运算、方法调用、分支、数组和集合访问。
public class PgoTraining {
    static int mix(int value, int i) {
        return (value * 17) ^ (i + (value >>> 11));
    }

    public static void main(String[] args) {
        int sum = 0;
        int[] buffer = new int[4096];
        HashMap<Integer, Integer> map = new HashMap<>();
        for (int i = 0; i < 150000; i++) {
            sum = mix(sum, i);
            buffer[i & 4095] = sum;
            if ((i & 31) == 0) map.put(i & 4095, sum);
        }
        for (int i = 0; i < 800000; i++) {
            sum = (sum << 3) + (sum ^ (i - 2));
            if ((i & 7) == 0) sum += buffer[i & 4095];
        }
        for (int value : map.values()) sum += value;
        System.out.println(sum);
    }
}
