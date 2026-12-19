package tomato.test;

import java.io.*;
import java.lang.management.ManagementFactory;
import java.time.Duration;
import java.util.Arrays;
import java.util.List;
import java.util.NoSuchElementException;
import java.util.concurrent.FutureTask;
import java.util.concurrent.TimeUnit;
import javax.management.MBeanServer;
import javax.management.ObjectName;
import redis.clients.jedis.Jedis;
import redis.clients.jedis.JedisPool;
import redis.clients.jedis.JedisPoolConfig;
import redis.clients.jedis.exceptions.JedisConnectionException;
import redis.clients.jedis.exceptions.JedisException;
import redis.clients.jedis.params.ClientKillParams;
import redis.clients.jedis.Transaction;

public class RedisChecks {
    private static void check(String name, boolean ok) {
        if (!ok) throw new AssertionError(name);
        System.out.println("tomato/test/Redis" + name + " passed");
    }

    // 两个虚拟机互读对方存入 Redis 的 Java 对象。
    private static final class Item implements Serializable {
        private static final long serialVersionUID = 1L;
        final String name;
        final int count;
        Item(String name, int count) {
            this.name = name;
            this.count = count;
        }
    }

    private static void writeItem(Jedis db, String key) throws IOException {
        ByteArrayOutputStream buf = new ByteArrayOutputStream();
        try (ObjectOutputStream out = new ObjectOutputStream(buf)) {
            out.writeObject(new Item("番茄", 42));
        }
        db.set(key.getBytes("UTF-8"), buf.toByteArray());
    }

    private static void readItem(Jedis db, String key) throws Exception {
        byte[] data = db.get(key.getBytes("UTF-8"));
        try (ObjectInputStream in = new ObjectInputStream(new ByteArrayInputStream(data))) {
            Item item = (Item) in.readObject();
            check("Object", "番茄".equals(item.name) && item.count == 42);
        }
    }

    private static void checkPool(int port, String key, Jedis control) throws Exception {
        JedisPoolConfig config = new JedisPoolConfig();
        config.setMaxTotal(1);
        config.setMaxWait(Duration.ofSeconds(10));
        config.setTestOnBorrow(true);
        MBeanServer server = ManagementFactory.getPlatformMBeanServer();
        ObjectName bean = new ObjectName("org.apache.commons.pool2:type=GenericObjectPool,name=pool");
        JedisPool pool = new JedisPool(config, "127.0.0.1", port);
        try (JedisPool ignored = pool) {
            long id;
            try (Jedis first = pool.getResource()) {
                id = first.clientId();
                first.set(key, "saved");
                first.multi().set(key, "uncommitted");
            }
            FutureTask<Long> borrower = new FutureTask<>(() -> {
                try (Jedis next = pool.getResource()) {
                    return next.clientId();
                }
            });
            try (Jedis second = pool.getResource()) {
                check("PoolReuse", second.clientId() == id && pool.getNumActive() == 1);
                check("PoolReset", "saved".equals(second.get(key)));
                check("PoolJmxRegistration", server.isRegistered(bean));

                // 确认子线程已在等待唯一的连接，再由主线程归还。
                new Thread(borrower).start();
                long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(5);
                while (pool.getNumWaiters() == 0 && System.nanoTime() < deadline) Thread.sleep(5);
                if (pool.getNumWaiters() != 1) throw new AssertionError("missing pool waiter");
            }
            check("PoolWait", borrower.get(5, TimeUnit.SECONDS) == id
                    && pool.getNumActive() == 0 && pool.getNumIdle() == 1);

            // 只关闭本次测试刚归还的空闲连接，下一次借用必须重新连接。
            long killed = control.clientKill(new ClientKillParams().id(Long.toString(id)));
            try (Jedis replacement = pool.getResource()) {
                check("PoolReconnect", killed == 1 && replacement.clientId() != id
                        && "saved".equals(replacement.get(key)));
            }
        }
        try (Jedis unexpected = pool.getResource()) {
            throw new AssertionError("borrowed from closed pool");
        } catch (JedisConnectionException expected) {
            check("PoolClose", pool.isClosed() && !server.isRegistered(bean)
                    && expected.getCause() instanceof IllegalStateException);
        }

        config.setMaxWait(Duration.ofMillis(200));
        try (JedisPool limited = new JedisPool(config, "127.0.0.1", port)) {
            try (Jedis only = limited.getResource()) {
                long start = System.nanoTime();
                try (Jedis unexpected = limited.getResource()) {
                    throw new AssertionError("borrowed beyond pool limit");
                } catch (JedisException expected) {
                    check("PoolTimeout", expected.getCause() instanceof NoSuchElementException
                            && System.nanoTime() - start >= TimeUnit.MILLISECONDS.toNanos(150)
                            && "PONG".equals(only.ping()));
                }
            }
            try (Jedis next = limited.getResource()) {
                check("PoolRecovery", "PONG".equals(next.ping()) && limited.getNumWaiters() == 0);
            }
        }
    }

    public static void main(String[] args) throws Exception {
        int port = Integer.parseInt(args[0]);
        String prefix = args[1];
        try (Jedis db = new Jedis("127.0.0.1", port)) {
            if ("verify".equals(prefix)) {
                readItem(db, "tomato:item");
                return;
            }
            check("Ping", "PONG".equals(db.ping()));
            String key = prefix + ":key";
            db.set(key, "缓存🍅");
            check("String", "缓存🍅".equals(db.get(key)) && db.del(key) == 1 && db.get(key) == null);

            db.setex(key, 60L, "temp");
            long ttl = db.ttl(key);
            long scheduled = db.pexpire(key, 100L);
            long deadline = System.nanoTime() + 5_000_000_000L;
            while (db.exists(key) && System.nanoTime() < deadline) Thread.sleep(10);
            check("Expiry", ttl > 0 && ttl <= 60 && scheduled == 1 && db.get(key) == null);

            String hash = prefix + ":hash";
            db.hset(hash, "name", "番茄");
            db.hincrBy(hash, "count", 2);
            check("Hash", db.hmget(hash, "name", "count").equals(Arrays.asList("番茄", "2")));

            Transaction tx = db.multi();
            tx.set(key, "40");
            tx.incrBy(key, 2);
            List<Object> results = tx.exec();
            check("Exec", results.equals(Arrays.asList("OK", 42L)) && "42".equals(db.get(key)));

            tx = db.multi();
            tx.del(key);
            tx.discard();
            check("Discard", "42".equals(db.get(key)));

            try (Jedis other = new Jedis("127.0.0.1", port)) {
                db.watch(key);
                other.set(key, "changed");
                tx = db.multi();
                tx.del(key);
                check("Watch", tx.exec() == null && "changed".equals(db.get(key)));
            }
            checkPool(port, prefix + ":pool", db);
            writeItem(db, prefix + ":item");
            if ("tomato".equals(prefix)) readItem(db, "java:item");
        }
    }
}
