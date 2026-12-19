package tomato.test;

import java.io.InputStream;
import java.math.BigDecimal;
import java.sql.*;
import org.apache.ibatis.annotations.Param;
import org.apache.ibatis.annotations.Select;
import org.apache.ibatis.builder.xml.XMLMapperBuilder;
import org.apache.ibatis.session.Configuration;
import org.apache.ibatis.session.SqlSession;
import org.apache.ibatis.session.SqlSessionFactoryBuilder;

public class JdbcChecks {
    private static void check(String name, boolean ok) {
        if (!ok) throw new AssertionError(name);
        System.out.println("tomato/test/" + name + " passed");
    }

    private static void jdbc(Connection c) throws SQLException {
        try (Statement s = c.createStatement();
             ResultSet r = s.executeQuery("SHOW SESSION STATUS LIKE 'Ssl_version'")) {
            check("JdbcTLS", r.next() && r.getString(2).startsWith("TLS"));
        }
        // 只比较返回的字符串会漏掉客户端和服务端对同一组字节使用不同编码的情况。
        try (Statement s = c.createStatement();
             ResultSet r = s.executeQuery("SELECT DATABASE(), @@character_set_client, "
                     + "@@character_set_connection, CHAR_LENGTH('番茄')")) {
            check("JdbcCatalog", r.next() && r.getString(1).equals(c.getCatalog()));
            check("JdbcUtf8", "utf8mb4".equals(r.getString(2))
                    && "utf8mb4".equals(r.getString(3)) && r.getInt(4) == 2);
        }
        try (PreparedStatement s = c.prepareStatement(
                "SELECT ? + 2 AS total, ? AS title, ? AS amount, CAST(? AS DATE) AS day_value, ? AS missing")) {
            s.setInt(1, 40);
            s.setString(2, "番茄 JDBC");
            s.setBigDecimal(3, new BigDecimal("12.50"));
            s.setDate(4, Date.valueOf("2024-02-29"));
            s.setNull(5, Types.VARCHAR);
            try (ResultSet r = s.executeQuery()) {
                check("JdbcParameters", r.next() && r.getInt("total") == 42
                        && "番茄 JDBC".equals(r.getString(2)));
                check("JdbcDecimal", new BigDecimal("12.50").compareTo(r.getBigDecimal("amount")) == 0);
                check("JdbcDate", Date.valueOf("2024-02-29").equals(r.getDate("day_value")));
                check("JdbcNull", r.getString(5) == null && r.wasNull() && !r.next());
            }
        }
        try (Statement s = c.createStatement()) {
            try {
                s.executeQuery("SELECT 1 +");
                throw new AssertionError("Expected SQL syntax error");
            } catch (SQLException e) {
                check("JdbcSyntaxError", "42000".equals(e.getSQLState()) && e.getErrorCode() == 1064);
            }
            try (ResultSet r = s.executeQuery("SELECT 1")) {
                check("JdbcRecovery", r.next() && r.getInt(1) == 1);
            }
        }
    }

    // 仅显式启用时运行。建表失败就终止，避免碰到同名的持久表。
    private static void transactions(Connection c) throws SQLException {
        try (Statement s = c.createStatement()) {
            s.execute("CREATE TEMPORARY TABLE tomato_jdbc_test (id INT PRIMARY KEY) ENGINE=InnoDB");
            c.setAutoCommit(false);
            try (PreparedStatement insert = c.prepareStatement("INSERT INTO tomato_jdbc_test VALUES (?)")) {
                for (int i = 1; i <= 3; i++) {
                    insert.setInt(1, i);
                    insert.addBatch();
                }
                check("JdbcBatch", insert.executeBatch().length == 3 && count(s) == 3);
                c.rollback();
                check("JdbcRollback", count(s) == 0);
                insert.setInt(1, 4);
                insert.executeUpdate();
                c.commit();
                c.rollback();
                check("JdbcCommit", count(s) == 1);
            } finally {
                c.rollback();
                c.setAutoCommit(true);
                s.execute("DROP TEMPORARY TABLE tomato_jdbc_test");
            }
        }
    }

    private static int count(Statement s) throws SQLException {
        try (ResultSet r = s.executeQuery("SELECT COUNT(*) FROM tomato_jdbc_test")) {
            r.next();
            return r.getInt(1);
        }
    }

    public static class Item {
        public int id;
        public String title;
        public BigDecimal amount;
    }

    public interface Mapper {
        @Select("SELECT #{id} AS id, #{title} AS title, 12.50 AS amount")
        Item byAnnotation(@Param("id") int id, @Param("title") String title);

        Item byXml(@Param("id") int id, @Param("title") String title);
    }

    private static void myBatis(Connection c) throws Exception {
        Configuration config = new Configuration();
        config.addMapper(Mapper.class);
        try (InputStream xml = JdbcChecks.class.getResourceAsStream("/ItemMapper.xml")) {
            new XMLMapperBuilder(xml, config, "ItemMapper.xml", config.getSqlFragments()).parse();
        }
        try (SqlSession session = new SqlSessionFactoryBuilder().build(config).openSession(c)) {
            Mapper mapper = session.getMapper(Mapper.class);
            Item a = mapper.byAnnotation(42, "番茄");
            check("MyBatisAnnotation", a.id == 42 && "番茄".equals(a.title)
                    && new BigDecimal("12.50").compareTo(a.amount) == 0);
            Item b = mapper.byXml(7, "中文");
            check("MyBatisXml", b.id == 7 && "中文".equals(b.title)
                    && new BigDecimal("3.25").compareTo(b.amount) == 0);
            check("MyBatisDynamicSql", "default".equals(mapper.byXml(8, null).title));
        }
    }

    public static void main(String[] args) throws Exception {
        String url = System.getenv("DB_URL");
        Connection db = DriverManager.getConnection(url, System.getenv("DB_USERNAME"), System.getenv("DB_PASSWORD"));
        try (Connection c = db) {
            jdbc(c);
            if (args.length == 1 && "--transactions".equals(args[0])) transactions(c);
            myBatis(c);
        }
        check("JdbcClose", db.isClosed());
    }
}
