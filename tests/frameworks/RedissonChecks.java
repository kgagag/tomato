package tomato.test;

import org.redisson.Redisson;
import org.redisson.api.*;
import org.redisson.config.Config;

import java.time.Duration;
import java.util.concurrent.FutureTask;
import java.util.concurrent.TimeUnit;

public class RedissonChecks {
    private static void check(String name, boolean ok) {
        if (!ok) throw new AssertionError(name);
        System.out.println("tomato/test/Redisson" + name + " passed");
    }

    public static void main(String[] args) throws Exception {
        String key = "redisson:" + args[1];
        Config cfg = new Config().setThreads(2).setNettyThreads(2);
        cfg.useSingleServer().setAddress("redis://127.0.0.1:" + args[0])
                .setConnectionMinimumIdleSize(1).setConnectionPoolSize(4);
        RedissonClient client = Redisson.create(cfg);
        try {
            RBucket<String> bucket = client.getBucket(key);
            bucket.set("缓存🍅", Duration.ofMinutes(5));
            check("String", "缓存🍅".equals(bucket.get()) && bucket.remainTimeToLive() > 0);
            check("Shared", "缓存🍅".equals(client.getBucket("redisson:java").get()));
            RMap<String, String> map = client.getMap(key + ":map");
            map.put("name", "番茄");
            check("Map", "番茄".equals(map.get("name")));
            RAtomicLong count = client.getAtomicLong(key + ":count");
            check("Counter", count.addAndGet(40) == 40 && count.compareAndSet(40, 42));
            check("Async", count.incrementAndGetAsync().get(10, TimeUnit.SECONDS) == 43);
            RLock lock = client.getLock(key + ":lock");
            lock.lock(30, TimeUnit.SECONDS);
            try {
                lock.lock(30, TimeUnit.SECONDS);
                check("Reentrant", lock.isHeldByCurrentThread() && lock.getHoldCount() == 2);
                lock.unlock();
                FutureTask<Boolean> contender = new FutureTask<>(() -> {
                    if (!lock.tryLock(200, 30000, TimeUnit.MILLISECONDS)) return false;
                    lock.unlock();
                    return true;
                });
                new Thread(contender).start();
                check("Contention", !contender.get(10, TimeUnit.SECONDS) && lock.getHoldCount() == 1);
            } finally {
                lock.unlock();
            }
            check("Unlock", !lock.isLocked());
            check("Delete", map.delete() && count.delete() && !count.isExists());
        } finally {
            client.shutdown(0, 5, TimeUnit.SECONDS);
        }
    }
}
