package tomato.test;

import org.springframework.beans.BeanInfoFactory;
import org.springframework.beans.factory.DisposableBean;
import org.springframework.beans.factory.InitializingBean;
import org.springframework.beans.factory.NoSuchBeanDefinitionException;
import org.springframework.beans.factory.support.AbstractBeanDefinition;
import org.springframework.beans.factory.support.DefaultListableBeanFactory;
import org.springframework.beans.factory.support.RootBeanDefinition;
import org.springframework.beans.factory.annotation.Autowired;
import org.springframework.context.annotation.AnnotationConfigApplicationContext;
import org.springframework.context.annotation.Bean;
import org.springframework.context.annotation.Configuration;
import org.springframework.context.support.GenericApplicationContext;
import org.springframework.core.io.support.SpringFactoriesLoader;

public class SpringProbe {
    public static class Repository {
        public String find() { return "tomato"; }
    }

    public static class Service implements InitializingBean, DisposableBean {
        final Repository repository;
        boolean ready;
        boolean destroyed;

        public Service(Repository repository) { this.repository = repository; }
        public void afterPropertiesSet() { ready = true; }
        public void destroy() { destroyed = true; }
    }

    public static class UserService {
        @Autowired private Repository repository;
        public String hello() { return "hello " + repository.find(); }
    }

    @Configuration
    public static class AppConfig {
        @Bean public Repository repository() { return new Repository(); }
        @Bean public UserService userService() { return new UserService(); }
    }

    private static void annotations() {
        try (AnnotationConfigApplicationContext context =
                     new AnnotationConfigApplicationContext(AppConfig.class)) {
            Repository repo = context.getBean(Repository.class);
            UserService service = context.getBean(UserService.class);
            check("bean", service == context.getBean("userService"));
            check("autowired", service.repository == repo);
            check("hello", "hello tomato".equals(service.hello()));
            check("configuration", context.getBean(AppConfig.class).repository() == repo);
        }
    }

    private static void check(String name, boolean ok) {
        if (!ok) throw new AssertionError(name);
        System.out.println("@@spring/" + name + "=true");
    }

    public static void main(String[] args) throws Exception {
        check("parameter", "repository".equals(Service.class.getConstructor(Repository.class)
                .getParameters()[0].getName()));
        DefaultListableBeanFactory factory = new DefaultListableBeanFactory();
        factory.registerBeanDefinition("repository", new RootBeanDefinition(Repository.class));
        Repository repository = factory.getBean(Repository.class);
        check("singleton", repository == factory.getBean("repository"));
        RootBeanDefinition prototype = new RootBeanDefinition(Repository.class);
        prototype.setScope("prototype");
        factory.registerBeanDefinition("copy", prototype);
        check("prototype", factory.getBean("copy") != factory.getBean("copy"));
        try {
            factory.getBean("missing");
            throw new AssertionError("missing");
        } catch (NoSuchBeanDefinitionException expected) {
            check("missing", "missing".equals(expected.getBeanName()));
        }

        ClassLoader loader = SpringProbe.class.getClassLoader();
        check("resource", SpringFactoriesLoader.loadFactoryNames(BeanInfoFactory.class, loader)
                .contains("org.springframework.beans.ExtendedBeanInfoFactory"));

        GenericApplicationContext context = new GenericApplicationContext();
        context.registerBeanDefinition("repository", new RootBeanDefinition(Repository.class));
        RootBeanDefinition definition = new RootBeanDefinition(Service.class);
        definition.setAutowireMode(AbstractBeanDefinition.AUTOWIRE_CONSTRUCTOR);
        context.registerBeanDefinition("service", definition);
        context.refresh();
        Service service = context.getBean(Service.class);
        check("injection", service.repository == context.getBean(Repository.class));
        check("call", "tomato".equals(service.repository.find()));
        check("init", service.ready && !service.destroyed);
        context.close();
        check("destroy", service.destroyed && !context.isActive());
        annotations();
    }
}
