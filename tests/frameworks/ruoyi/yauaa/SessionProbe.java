import com.ruoyi.common.utils.http.UserAgentUtils;

public final class SessionProbe {
    public static void main(String[] args) throws Exception {
        String ua = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 "
                + "Chrome/121.0.0.0 Safari/537.36";
        long start = System.nanoTime();
        Class.forName("com.ruoyi.common.utils.http.UserAgentUtils");
        long initialized = System.nanoTime();
        String os = UserAgentUtils.getOperatingSystem(ua);
        String browser = UserAgentUtils.getBrowser(ua);
        long first = System.nanoTime();
        String repeatedOS = UserAgentUtils.getOperatingSystem(ua);
        String repeatedBrowser = UserAgentUtils.getBrowser(ua);
        long warm = System.nanoTime();
        String other = UserAgentUtils.getBrowser(
                "Mozilla/5.0 (X11; Linux x86_64; rv:122.0) Gecko/20100101 Firefox/122.0");
        long end = System.nanoTime();
        if (!"Mac OS 10.15.7".equals(os) || !"Chrome 121".equals(browser)
                || !os.equals(repeatedOS) || !browser.equals(repeatedBrowser)
                || !"Firefox 122.0".equals(other)) {
            throw new AssertionError(os + " / " + browser + " / " + other);
        }
        System.out.println("YAUAA_NS " + (initialized - start) + " " + (first - initialized)
                + " " + (warm - first) + " " + (end - warm));
    }
}
