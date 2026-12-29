// Fixed input formats keep the benchmark small. Parsers only accept the generated grammar.
final class Applications extends Input {
    static final class Order {
        int cents, quantity, discount, tax, region;
    }

    private Order[] orders;
    private Text.Buffer expression, json;
    private int[][] edges;
    private int[] queue, distance;
    private boolean[] visited;

    Applications(int seed) { super(seed); }

    void prepareOrders() {
        orders = new Order[100000];
        for (int i = 0; i < orders.length; i++) {
            Order o = new Order();
            o.cents = 100 + (next() & 65535);
            o.quantity = (next() & 15) + 1;
            o.discount = next() & 31;
            o.tax = next() & 15;
            o.region = next() & 31;
            orders[i] = o;
        }
    }

    private final long[] totals = new long[32];
    long settlement() {
        for (int i = 0; i < totals.length; i++) totals[i] = 0;
        for (int i = 0; i < orders.length; i++) {
            Order o = orders[i];
            int price = o.cents * o.quantity * (100 - o.discount) / 100;
            totals[o.region] += price + (price * o.tax + 50) / 100;
        }
        long sum = 0;
        for (int i = 0; i < totals.length; i++) sum += totals[i] * (i + 1);
        return sum;
    }

    int database() {
        Structures.Table index = new Structures.Table(1024);
        for (int i = 0; i < 2048; i++) index.put(data[i], data[i + 2048]);
        int sum = 0;
        for (int i = 0; i < 2048; i++) {
            int key = data[i], amount = index.get(key);
            if (amount > 0) {
                sum += amount;
                index.put(key, amount - 1);
            }
            if ((i & 3) == 0) index.remove(key);
        }
        return sum ^ index.checksum();
    }

    void prepareExpression() {
        expression = new Text.Buffer(8192);
        for (int i = 0; i < 256; i++) {
            if (i != 0) expression.put('+');
            expression.put('(');
            expression.decimal(data[i] & 255);
            expression.put('-');
            expression.decimal(data[i + 256] & 255);
            expression.put(')');
            expression.put('*');
            expression.decimal(data[i + 512] & 255);
        }
        expression.put(';');
    }

    private static final class Expr {
        char op;
        int value;
        Expr left, right;
        Expr(int number) { value = number; }
        Expr(char token, Expr a, Expr b) { op = token; left = a; right = b; }
        int eval() {
            if (op == 0) return value;
            int a = left.eval(), b = right.eval();
            if (op == '+') return a + b;
            if (op == '-') return a - b;
            return a * b;
        }
    }

    private static final class Parser {
        final char[] src;
        int pos;
        Parser(char[] chars) { src = chars; }

        boolean take(char token) {
            if (src[pos] != token) return false;
            pos++;
            return true;
        }

        int number() {
            int n = 0;
            while (src[pos] >= '0' && src[pos] <= '9') n = n * 10 + (src[pos++] - '0');
            return n;
        }

        Expr atom() {
            if (!take('(')) return new Expr(number());
            Expr value = sum();
            pos++; // ')'
            return value;
        }

        Expr product() {
            Expr value = atom();
            while (take('*')) value = new Expr('*', value, atom());
            return value;
        }

        Expr sum() {
            Expr value = product();
            while (src[pos] == '+' || src[pos] == '-') value = new Expr(src[pos++], value, product());
            return value;
        }

        int field() {
            pos++; // opening quote
            int hash = 0;
            while (src[pos] != '"') hash = hash * 31 + src[pos++];
            pos += 2; // closing quote and colon
            return hash;
        }

        Record object() {
            pos++; // '{'
            Record r = new Record();
            while (true) {
                int name = field();
                if (name == 'i' * 31 + 'd') r.id = number();
                else r.value = number();
                if (!take(',')) break;
            }
            pos++; // '}'
            return r;
        }
    }

    int evaluate() {
        Parser p = new Parser(expression.chars);
        Expr tree = p.sum();
        return tree.eval() ^ p.pos;
    }

    private static final class Record {
        int id, value;
    }

    void prepareJson() {
        json = new Text.Buffer(8192);
        char[] begin = {'{','"','i','d','"',':'};
        char[] middle = {',','"','v','a','l','u','e','"',':'};
        json.put('[');
        for (int i = 0; i < 256; i++) {
            if (i > 0) json.put(',');
            json.append(begin);
            json.decimal(i);
            json.append(middle);
            json.decimal(data[i] & 65535);
            json.put('}');
        }
        json.put(']');
    }

    int parseJson() {
        Parser p = new Parser(json.chars);
        Record[] rows = new Record[256];
        int size = 0;
        p.pos++; // '['
        do {
            rows[size++] = p.object();
        } while (p.take(','));
        int h = 1;
        for (int i = 0; i < size; i++) h = h * 31 + rows[i].id * rows[i].value;
        return h ^ p.pos;
    }

    void prepareGraph() {
        edges = new int[1024][4];
        queue = new int[edges.length];
        distance = new int[edges.length];
        visited = new boolean[edges.length];
        for (int i = 0; i < edges.length; i++) {
            edges[i][0] = (i + 1) & 1023;
            for (int j = 1; j < 4; j++) edges[i][j] = next() & 1023;
        }
    }

    // BFS gives shortest distances in an unweighted graph. Reuse the queue as a DFS stack.
    int graph() {
        int start = data[0] & 1023;
        for (int i = 0; i < edges.length; i++) { distance[i] = -1; visited[i] = false; }
        int front = 0, end = 0;
        queue[end++] = start;
        distance[start] = 0;
        while (front < end) {
            int x = queue[front++];
            int[] neighbors = edges[x];
            for (int j = 0; j < neighbors.length; j++) {
                int y = neighbors[j];
                if (distance[y] < 0) {
                    distance[y] = distance[x] + 1;
                    queue[end++] = y;
                }
            }
        }
        int top = 0, h = 1;
        queue[top++] = start;
        visited[start] = true;
        while (top > 0) {
            int x = queue[--top];
            h = h * 31 + x * distance[x];
            int[] neighbors = edges[x];
            for (int j = 0; j < neighbors.length; j++) {
                int y = neighbors[j];
                if (!visited[y]) {
                    visited[y] = true;
                    queue[top++] = y;
                }
            }
        }
        return h;
    }
}
