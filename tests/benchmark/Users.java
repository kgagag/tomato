public final class Users {
    static class User {
        int age, score;
        long balance;
        String name;

        User(int i) {
            age = i;
            score = i + 3;
            balance = 7L * i;
            name = "Tomato";
        }
    }

    public static void main(String[] args) {
        User[] users = new User[1_000_000];
        for (int i = 0; i < users.length; i++) {
            users[i] = new User(i);
        }
        System.gc();
        long total = 0;
        for (int i = 0; i < users.length; i++) {
            User u = users[i];
            if (u.age != i || u.score != i + 3 || u.balance != 7L * i || u.name != "Tomato") {
                throw new AssertionError(i);
            }
            total += u.balance;
        }
        System.out.println(total);
    }
}
