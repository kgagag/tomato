package tomato.test;

public class Test86 {
    public int test(){
        String[][][] strings = new String[10][1][1];
        int[][][][] ints = new int[1][1][0][1];
        boolean[][][][] booleans = new boolean[1][1][0][1];
        byte[]  bytes = new byte[1];
        char[][][][] chars = new char[1][1][0][1];
        short[][][][] shorts = new short[1][1][0][1];
        long[][][][] longs = new long[1][1][0][1];
        double[][][][] doubles = new double[1][1][0][1];
        float[][][][] floats = new float[1][1][0][1];
        return strings.getClass().getComponentType() == String[][].class
                && strings.getClass().getComponentType().getComponentType() == String[].class
                && ints.getClass().getComponentType() == int[][][].class
                && booleans.getClass().getComponentType() == boolean[][][].class
                && bytes.getClass().getComponentType() == byte.class
                && chars.getClass().getComponentType() == char[][][].class
                && shorts.getClass().getComponentType() == short[][][].class
                && longs.getClass().getComponentType() == long[][][].class
                && doubles.getClass().getComponentType() == double[][][].class
                && floats.getClass().getComponentType().getComponentType().getComponentType() == float[].class
                ? Result.SUCCESS : Result.FAILED;
    }

    public static void main(String[] args) {
        Result.report(86, new Test86().test());
    }
}
