package tomato.boot;

import org.springframework.context.annotation.Profile;
import org.springframework.data.redis.core.RedisTemplate;
import org.springframework.data.redis.core.StringRedisTemplate;
import org.springframework.stereotype.Service;
import tomato.boot.OrderController.Order;

@Service
@Profile("redis")
public class RedisOrderStore implements OrderController.Store {
    private final StringRedisTemplate counters;
    private final RedisTemplate<Object, Object> orders;

    public RedisOrderStore(StringRedisTemplate counters, RedisTemplate<Object, Object> orders) {
        this.counters = counters;
        this.orders = orders;
    }

    public void save(Order order) {
        order.id = counters.opsForValue().increment("order:sequence");
        orders.opsForValue().set("order:" + order.id, order);
    }

    public Order find(long id) {
        return (Order) orders.opsForValue().get("order:" + id);
    }

    public void delete(long id) {
        orders.delete("order:" + id);
    }
}
