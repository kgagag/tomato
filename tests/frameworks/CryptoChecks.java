package tomato.test;

import java.util.Arrays;
import javax.crypto.Cipher;
import javax.crypto.spec.SecretKeySpec;
import cn.hutool.crypto.SecureUtil;
import cn.hutool.crypto.symmetric.AES;
import org.apache.commons.codec.digest.DigestUtils;
import org.bouncycastle.crypto.BlockCipher;
import org.bouncycastle.crypto.digests.SHA256Digest;
import org.bouncycastle.crypto.engines.AESEngine;
import org.bouncycastle.crypto.params.KeyParameter;

public class CryptoChecks {
    // 仅用固定的公开测试向量验证一个 AES 分组。
    static final byte[] KEY = new byte[16];
    static final byte[] PLAIN = new byte[16];
    static {
        for (int i = 0; i < 16; i++) {
            KEY[i] = (byte) i;
            PLAIN[i] = (byte) (i * 17);
        }
    }

    static String hex(byte[] data) {
        StringBuilder s = new StringBuilder();
        for (byte b : data) s.append(Integer.toHexString(256 + (b & 255)).substring(1));
        return s.toString();
    }

    static void check(byte[] encrypted, byte[] decrypted) {
        if (!"69c4e0d86a7b0430d8cdb78070b4c55a".equals(hex(encrypted))
                || !Arrays.equals(PLAIN, decrypted)) throw new AssertionError("AES");
        System.out.println(hex(encrypted));
    }

    public static class BouncyAES {
        public static void main(String[] args) {
            BlockCipher aes = AESEngine.newInstance();
            KeyParameter key = new KeyParameter(KEY);
            byte[] encrypted = new byte[16];
            byte[] decrypted = new byte[16];
            aes.init(true, key);
            aes.processBlock(PLAIN, 0, encrypted, 0);
            aes.init(false, key);
            aes.processBlock(encrypted, 0, decrypted, 0);
            check(encrypted, decrypted);
        }
    }

    public static class JceAES {
        public static void main(String[] args) throws Exception {
            Cipher cipher = Cipher.getInstance("AES/ECB/NoPadding");
            SecretKeySpec key = new SecretKeySpec(KEY, "AES");
            cipher.init(Cipher.ENCRYPT_MODE, key);
            byte[] encrypted = cipher.doFinal(PLAIN);
            cipher.init(Cipher.DECRYPT_MODE, key);
            check(encrypted, cipher.doFinal(encrypted));
        }
    }

    public static class HutoolAES {
        public static void main(String[] args) {
            AES aes = SecureUtil.aes(KEY);
            byte[] encrypted = aes.encrypt(PLAIN);
            if (!Arrays.equals(PLAIN, aes.decrypt(encrypted))) throw new AssertionError("AES");
            System.out.println(hex(encrypted));
        }
    }

    public static class BouncySHA256 {
        public static void main(String[] args) {
            SHA256Digest digest = new SHA256Digest();
            digest.update(PLAIN, 0, PLAIN.length);
            byte[] out = new byte[digest.getDigestSize()];
            digest.doFinal(out, 0);
            System.out.println(hex(out));
        }
    }

    public static class CodecSHA256 {
        public static void main(String[] args) {
            System.out.println(DigestUtils.sha256Hex(PLAIN));
        }
    }
}
