import java.util.Objects;

/**
 * Entry point the C shim calls for every COBOL CALL of the module. One candidate instance and one
 * ProgramContext live as long as the JVM, i.e. the batch step's COBOL run unit, so WORKING-STORAGE
 * kept in the context and state kept in Java fields both carry over between calls, as they would
 * for the COBOL module.
 */
public final class LegibleBridge {
  private static final String LINKAGE = Objects.requireNonNull(System.getProperty("legible.linkage"));
  private static final ProgramContract PROGRAM = new CandidateProgram();
  private static final ProgramContext CTX = new ProgramContext();

  static {
    CTX.env = new NativeHostEnv();
    CTX.maxSteps = 100_000_000;
  }

  private LegibleBridge() {}

  public static int call(byte[] linkage) {
    CTX.linkage.clear();
    CTX.linkage.put(LINKAGE, linkage);
    CTX.returnCode = 0;
    CTX.env.trace.clear();
    PROGRAM.execute(CTX);
    if (CTX.stepBudgetExhausted) throw new IllegalStateException("step budget exhausted");
    return CTX.returnCode;
  }
}

/** Host environment of the live run: CALLs go to the real COBOL modules (through the shim). */
final class NativeHostEnv extends HostEnv {
  NativeHostEnv() {
    super(0L);
  }

  static native void nativeCall(String target, byte[][] args);

  @Override
  public void call(String target, byte[]... args) {
    nativeCall(target, args == null ? new byte[0][] : args);
  }

  @Override
  public void display(String text) {
    System.out.println(text);
    System.out.flush();
  }
}
