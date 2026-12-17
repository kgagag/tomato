package tomato.test;

public class Test97 {
    public int test()  {
        try {
            Class<?> clazz = Class.forName("java.lang.String");
            return clazz == String.class && "java.lang.String".equals(clazz.getName()) ? Result.SUCCESS : Result.FAILED;
        }catch (Exception e){
            return Result.FAILED;
        }
    }

}
