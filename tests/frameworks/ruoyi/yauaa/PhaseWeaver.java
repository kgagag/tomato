import java.nio.file.Files;
import java.nio.file.Paths;
import org.springframework.asm.ClassReader;
import org.springframework.asm.ClassVisitor;
import org.springframework.asm.ClassWriter;
import org.springframework.asm.MethodVisitor;
import org.springframework.asm.Opcodes;

/** Host-side only. Time selected boundaries in temporary copies of Yauaa 7.32.0. */
public final class PhaseWeaver implements Opcodes {
    public static void main(String[] args) throws Exception {
        String mode = args[0];
        for (int i = 1; i < args.length; i++) {
            String path = args[i];
            ClassReader reader = new ClassReader(Files.readAllBytes(Paths.get(path)));
            ClassWriter writer = new ClassWriter(reader, ClassWriter.COMPUTE_MAXS);
            reader.accept(new ClassVisitor(ASM9, writer) {
                @Override
                public MethodVisitor visitMethod(int access, String name, String desc,
                                                 String signature, String[] exceptions) {
                    MethodVisitor original = super.visitMethod(access, name, desc, signature, exceptions);
                    String cls = reader.getClassName();
                    if (cls.endsWith("/UserAgentStringMatchMaker")
                            && (mode.equals("index") || mode.equals("pathControl"))) {
                        if (name.equals("initializeMatchers")) {
                            // Observe the original map once, outside calculateInformPath.
                            return new MethodVisitor(ASM9, original) {
                                @Override public void visitCode() {
                                    super.visitCode();
                                    mv.visitVarInsn(ALOAD, 0);
                                    mv.visitFieldInsn(GETFIELD, cls, "informMatcherActions", "Ljava/util/Map;");
                                    mv.visitFieldInsn(PUTSTATIC, "IndexProbe", "index", "Ljava/util/Map;");
                                }
                            };
                        }
                        if (name.equals("informMeAbout") && mode.equals("index")) {
                            // Defer only main-index writes. Range and prefix registrations stay live.
                            original.visitCode();
                            original.visitVarInsn(ALOAD, 1);
                            original.visitVarInsn(ALOAD, 2);
                            original.visitMethodInsn(INVOKESTATIC, "IndexProbe", "capture", desc, false);
                            original.visitInsn(RETURN);
                            original.visitMaxs(2, 3);
                            original.visitEnd();
                            return null;
                        }
                        return original;
                    }
                    if (cls.endsWith("/ConfigLoader") && name.equals("loadResources"))
                        return new Timer(original, 0);
                    if (cls.endsWith("/ConfigLoader") && name.equals("loadYaml"))
                        return new Timer(original, 1);
                    if (cls.endsWith("/UserAgentStringMatchMaker") && name.equals("finalizeLoadingRules"))
                        return new Timer(original, 3);
                    if (cls.endsWith("/MatcherAction") && name.equals("initialize"))
                        return new Timer(original, -1);
                    if (cls.endsWith("/ScannerImpl") && name.equals("fetchMoreTokens"))
                        return new Timer(original, 7);
                    if (cls.endsWith("/UserAgentStringMatchMaker") && name.equals("informMeAbout"))
                        return new Timer(original, 8);
                    return original;
                }
            }, 0);
            Files.write(Paths.get(path), writer.toByteArray());
        }
    }

    private static final class Timer extends MethodVisitor {
        final int method;

        Timer(MethodVisitor mv, int method) {
            super(ASM9, mv);
            this.method = method;
        }

        void mark(String call, int id) {
            mv.visitIntInsn(BIPUSH, id);
            mv.visitMethodInsn(INVOKESTATIC, "PhaseProbe", call, "(I)V", false);
        }

        @Override public void visitCode() {
            super.visitCode();
            if (method >= 0) mark("start", method);
        }

        @Override public void visitInsn(int opcode) {
            if (method >= 0 && opcode == RETURN) mark("stop", method);
            super.visitInsn(opcode);
        }

        @Override public void visitMethodInsn(int opcode, String owner, String name,
                                              String desc, boolean itf) {
            // Only time the outer call to calculateInformPath, never its recursion.
            int id = -1;
            if (method == 1 && name.equals("compose")) id = 2;
            if (method == -1 && name.equals("parseWalkerExpression")) id = 4;
            if (method == -1 && name.equals("calculateInformPath")) id = 6;
            if (id >= 0) mark("start", id);
            super.visitMethodInsn(opcode, owner, name, desc, itf);
            if (id >= 0) mark("stop", id);
            if (id == 4) mark("start", 5);
            if (method == -1 && owner.endsWith("/TreeExpressionEvaluator") && name.equals("<init>"))
                mark("stop", 5);
        }
    }
}
