package tomato.test;

import java.lang.annotation.Retention;
import java.lang.annotation.RetentionPolicy;
import java.lang.annotation.ElementType;
import java.lang.annotation.Target;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;

@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.TYPE_USE)
@interface Usage {
    String value();
}

@AnnotationProbe.Mark("中文")
public class AnnotationProbe extends @Usage("base") Object {
    public @Usage("field") String field;

    public @Usage("return") String echo(@Usage("argument") String value) {
        return value;
    }
    @Retention(RetentionPolicy.RUNTIME)
    public @interface Mark {
        String value();
        int count() default 7;
        long id() default 4294967297L;
        float ratio() default 1.5f;
        double amount() default -4.25;
        Class<?> type() default String.class;
    }

    @Mark(value="method", count=12)
    public void call(@Mark("parameter") int number) {}

    public static void main(String[] args) throws Exception {
        Class<?> type = AnnotationProbe.class;
        Mark mark = type.getAnnotation(Mark.class);
        System.out.println("@@annotation/value=" + mark.value());
        System.out.println("@@annotation/defaults=" + mark.count() + "/" + mark.id()
                + "/" + mark.ratio() + "/" + mark.amount());
        System.out.println("@@annotation/type=" + mark.type().getName());
        System.out.println("@@annotation/proxy=" + Proxy.isProxyClass(mark.getClass()));
        Method method = type.getDeclaredMethod("call", int.class);
        Mark declared = method.getDeclaredAnnotation(Mark.class);
        System.out.println("@@annotation/method=" + declared.value() + "/" + declared.count());
        System.out.println("@@annotation/param=" + ((Mark) method.getParameterAnnotations()[0][0]).value());
        System.out.println("@@annotation/nested=" + type.getDeclaredClasses()[0].getName());
        System.out.println("@@annotation/package=" + type.getPackage().getName()
                + "/" + (type.getPackage() == Mark.class.getPackage()));
        Method echo = type.getMethod("echo", String.class);
        System.out.println("@@annotation/superType=" + type.getAnnotatedSuperclass().getAnnotation(Usage.class).value());
        System.out.println("@@annotation/fieldType=" + type.getField("field").getAnnotatedType().getAnnotation(Usage.class).value());
        System.out.println("@@annotation/returnType=" + echo.getAnnotatedReturnType().getAnnotation(Usage.class).value());
        System.out.println("@@annotation/parameterType=" + echo.getAnnotatedParameterTypes()[0].getAnnotation(Usage.class).value());
    }
}
