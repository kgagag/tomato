package tomato.boot;

import java.io.Serializable;
import java.util.Collections;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicLong;
import org.springframework.cache.annotation.CacheEvict;
import org.springframework.cache.annotation.Cacheable;
import org.springframework.context.annotation.Profile;
import org.springframework.http.HttpStatus;
import org.springframework.http.converter.HttpMessageNotReadableException;
import org.springframework.stereotype.Service;
import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping("/orders")
public class OrderController {
    public static class Order implements Serializable {
        private static final long serialVersionUID = 1L;
        public long id;
        public String product;
        public int quantity;
    }

    interface Store {
        void save(Order order);
        Order find(long id);
        void delete(long id);
    }

    @Service
    @Profile("!redis")
    static class MemoryStore implements Store {
        private final AtomicLong sequence = new AtomicLong();
        private final Map<Long, Order> orders = new ConcurrentHashMap<>();

        public void save(Order order) {
            order.id = sequence.incrementAndGet();
            orders.put(order.id, order);
        }

        public Order find(long id) {
            return orders.get(id);
        }

        public void delete(long id) {
            orders.remove(id);
        }
    }

    @Service
    static class OrderService {
        private final Store store;
        private final AtomicLong reads = new AtomicLong();

        OrderService(Store store) {
            this.store = store;
        }

        public void create(Order order) {
            if (order.product == null || order.quantity <= 0) throw new IllegalArgumentException();
            store.save(order);
        }

        @Cacheable("orders")
        public Order find(long id) {
            reads.incrementAndGet();
            Order order = store.find(id);
            if (order == null) throw new OrderNotFound();
            return order;
        }

        @CacheEvict("orders")
        public void delete(long id) {
            store.delete(id);
        }

        public long readCount() {
            return reads.get();
        }
    }

    private final OrderService service;

    public OrderController(OrderService service) {
        this.service = service;
    }

    // 测试用计数器。命中缓存时不应再进入查询方法。
    @GetMapping("/reads")
    public Map<String, Long> reads() {
        return Collections.singletonMap("reads", service.readCount());
    }

    @PostMapping
    @ResponseStatus(HttpStatus.CREATED)
    public Order create(@RequestBody Order order) {
        service.create(order);
        return order;
    }

    @GetMapping("/{id}")
    public Order find(@PathVariable("id") long id) {
        return service.find(id);
    }

    @DeleteMapping("/{id}")
    @ResponseStatus(HttpStatus.NO_CONTENT)
    public void delete(@PathVariable("id") long id) {
        service.delete(id);
    }

    static class OrderNotFound extends RuntimeException {}

    @RestControllerAdvice
    static class Errors {
        @ExceptionHandler(OrderNotFound.class)
        @ResponseStatus(HttpStatus.NOT_FOUND)
        public Map<String, String> missing() {
            return Collections.singletonMap("error", "order not found");
        }

        @ExceptionHandler({IllegalArgumentException.class, HttpMessageNotReadableException.class})
        @ResponseStatus(HttpStatus.BAD_REQUEST)
        public Map<String, String> invalid() {
            return Collections.singletonMap("error", "invalid order");
        }
    }
}
