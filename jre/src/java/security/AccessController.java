package java.security;

// Tomato 不维护安全上下文，保留回调的返回值和异常包装规则。
public final class AccessController {
    private AccessController() {}

    public static AccessControlContext getContext() {
        return new AccessControlContext(null, true);
    }

    public static native <T> T doPrivileged(PrivilegedAction<T> action);

    public static <T> T doPrivileged(PrivilegedAction<T> action, AccessControlContext context) {
        return doPrivileged(action);
    }

    public static <T> T doPrivileged(PrivilegedExceptionAction<T> action)
            throws PrivilegedActionException {
        try {
            return action.run();
        } catch (RuntimeException e) {
            throw e;
        } catch (Exception e) {
            throw new PrivilegedActionException(e);
        }
    }
}
