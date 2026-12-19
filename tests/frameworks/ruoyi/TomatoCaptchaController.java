package com.ruoyi.tomato;

import com.google.code.kaptcha.Constants;
import com.google.code.kaptcha.Producer;
import java.io.IOException;
import javax.annotation.Resource;
import javax.servlet.http.HttpServletRequest;
import javax.servlet.http.HttpServletResponse;
import org.springframework.stereotype.Controller;
import org.springframework.web.bind.annotation.GetMapping;

// 仅在 Tomato 的若依测试包中注册。继续由若依出题、由 Shiro 校验和清除验证码。
@Controller
public class TomatoCaptchaController {
    @Resource(name = "captchaProducerMath")
    private Producer math;
    @Resource(name = "captchaProducer")
    private Producer chars;

    @GetMapping(value = "/captcha/captchaImage", params = "type")
    public void image(HttpServletRequest request, HttpServletResponse response) throws IOException {
        String type = request.getParameter("type");
        String text, answer;
        if ("math".equals(type)) {
            String challenge = math.createText();
            int separator = challenge.lastIndexOf('@');
            text = challenge.substring(0, separator);
            answer = challenge.substring(separator + 1);
        } else if ("char".equals(type)) {
            text = answer = chars.createText();
        } else {
            response.sendError(400);
            return;
        }
        byte[] png = CaptchaPng.draw(text);
        request.getSession().setAttribute(Constants.KAPTCHA_SESSION_KEY, answer);
        response.setHeader("Cache-Control", "no-store, no-cache, must-revalidate");
        response.setContentType("image/png");
        response.setContentLength(png.length);
        response.getOutputStream().write(png);
    }
}
