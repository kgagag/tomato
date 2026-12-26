package tomato.boot;

import org.springframework.boot.SpringApplication;
import org.springframework.boot.autoconfigure.SpringBootApplication;
import org.springframework.boot.web.servlet.context.ServletWebServerApplicationContext;
import org.springframework.cache.annotation.EnableCaching;
import org.springframework.web.bind.annotation.GetMapping;
import org.springframework.web.bind.annotation.RequestParam;
import org.springframework.web.bind.annotation.RestController;

@SpringBootApplication
@EnableCaching
@RestController
public class BootChecks {
    @GetMapping("/hello")
    public String hello(@RequestParam("name") String name) {
        return "Hello " + name;
    }

    public static void main(String[] args) throws Exception {
        if (Boolean.getBoolean("spring.backgroundpreinitializer.ignore")) {
            throw new AssertionError("Boot background initialization disabled");
        }
        try (ServletWebServerApplicationContext context =
                     (ServletWebServerApplicationContext) SpringApplication.run(BootChecks.class, args)) {
            System.out.println("PORT=" + context.getWebServer().getPort());
            System.out.flush();
            System.in.read(); // 外部客户端完成请求后通知容器关闭。
        }
        System.out.println("tomato/test/BootClose passed");
    }
}
