package tomato.test;

import io.lettuce.core.RedisClient;
import io.lettuce.core.RedisFuture;
import io.lettuce.core.TransactionResult;
import io.lettuce.core.api.StatefulRedisConnection;
import io.lettuce.core.api.sync.RedisCommands;

import java.time.Duration;
import java.util.concurrent.TimeUnit;

public class LettuceChecks {
    private static void check(String name, boolean ok) {
        if (!ok) throw new AssertionError(name);
        System.out.println("tomato/test/Lettuce" + name + " passed");
    }

    public static void main(String[] args) throws Exception {
        String key = "lettuce:" + args[1];
        RedisClient client = RedisClient.create("redis://127.0.0.1:" + args[0]);
        try (StatefulRedisConnection<String, String> conn = client.connect()) {
            RedisCommands<String, String> db = conn.sync();
            check("Ping", "PONG".equals(db.ping()));
            db.setex(key, 300, "缓存🍅");
            check("String", "缓存🍅".equals(db.get(key)) && db.ttl(key) > 0);
            check("Shared", "缓存🍅".equals(db.get("lettuce:java")));
            db.hset(key + ":map", "name", "番茄");
            check("Hash", "番茄".equals(db.hget(key + ":map", "name")));
            String count = key + ":count";
            db.multi();
            db.set(count, "40");
            db.incrby(count, 2);
            TransactionResult tx = db.exec();
            check("Transaction", tx.size() == 2 && Long.valueOf(42).equals(tx.get(1)));
            RedisFuture<Long> a = conn.async().incr(count);
            RedisFuture<Long> b = conn.async().incr(count);
            check("Async", a.get(10, TimeUnit.SECONDS) == 43 && b.get(10, TimeUnit.SECONDS) == 44);
            check("Reactive", "44".equals(conn.reactive().get(count).block(Duration.ofSeconds(10))));
            check("Delete", db.del(count, key + ":map") == 2 && db.get(count) == null);
        } finally {
            client.shutdown(0, 5, TimeUnit.SECONDS);
        }
    }
}
