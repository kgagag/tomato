package tomato.test;

import java.io.*;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;

public class ObjectStreamTest {
    private static class Parent {
        static int calls;
        int inherited;
        protected Parent() {
            calls++;
            inherited = 7;
        }
    }

    private static final class Node extends Parent implements Serializable {
        private static final long serialVersionUID = 42L;
        static int calls;
        private final String name;
        transient int scratch = 99;
        Node next;
        Node other;
        Node(String name) {
            calls++;
            this.name = name;
        }
    }

    static byte[] encode(Object value) throws IOException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        try (ObjectOutputStream out = new ObjectOutputStream(bytes)) {
            out.writeObject(value);
        }
        return bytes.toByteArray();
    }

    static Object roundTrip(Object value) throws IOException, ClassNotFoundException {
        try (ObjectInputStream in = new ObjectInputStream(new ByteArrayInputStream(encode(value)))) {
            return in.readObject();
        }
    }

    public static int testConstructor() throws IOException, ClassNotFoundException {
        Node original = new Node("番茄\0🍅");
        original.inherited = 88;
        int parents = Parent.calls;
        int nodes = Node.calls;
        Node copy = (Node) roundTrip(original);
        return copy != original && original.name.equals(copy.name) && copy.scratch == 0
                && copy.inherited == 7 && Parent.calls == parents + 1 && Node.calls == nodes
                ? Result.SUCCESS : Result.FAILED;
    }

    public static int testReferences() throws IOException, ClassNotFoundException {
        Node original = new Node("shared");
        original.next = original;
        original.other = original;
        Node copy = (Node) roundTrip(original);
        return copy != original && copy.next == copy && copy.other == copy ? Result.SUCCESS : Result.FAILED;
    }

    public static int testCollections() throws IOException, ClassNotFoundException {
        HashMap<String, ArrayList<String>> map = new HashMap<>();
        map.put("水果", new ArrayList<>(Arrays.asList("番茄", null, "苹果")));
        return map.equals(roundTrip(map)) ? Result.SUCCESS : Result.FAILED;
    }

    public static int testReset() throws IOException, ClassNotFoundException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        try (ObjectOutputStream out = new ObjectOutputStream(bytes)) {
            Node node = new Node("first");
            out.writeObject(node);
            node.next = new Node("second");
            out.writeObject(node);
            out.reset();
            out.writeObject(node);
        }
        try (ObjectInputStream in = new ObjectInputStream(new ByteArrayInputStream(bytes.toByteArray()))) {
            Node first = (Node) in.readObject();
            Node same = (Node) in.readObject();
            Node fresh = (Node) in.readObject();
            return first == same && first.next == null && fresh != first && "second".equals(fresh.next.name)
                    ? Result.SUCCESS : Result.FAILED;
        }
    }

    public static int testInvalidHeader() throws IOException {
        try (ObjectInputStream ignored = new ObjectInputStream(new ByteArrayInputStream(new byte[4]))) {
            return Result.FAILED;
        } catch (StreamCorruptedException expected) {
            return Result.SUCCESS;
        }
    }

    public static void main(String[] args) throws Exception {
        Result.check("ObjectStreamTest", testConstructor());
        Result.check("ObjectStreamTest", testReferences());
        Result.check("ObjectStreamTest", testCollections());
        Result.check("ObjectStreamTest", testReset());
        Result.check("ObjectStreamTest", testInvalidHeader());
    }
}
