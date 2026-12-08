import java.math.BigDecimal;
import java.time.LocalDate;

/** Hand-written DATEUTIL callee contract: VALD, ADDD, DIFF only. Unmodeled functions are traced. */
final class FaithfulDateutil {
  private static final LocalDate EPOCH = LocalDate.of(1600, 12, 31); // INTEGER-OF-DATE(16010101) = 1

  static LocalDate parse(long yyyymmdd) {
    int y = (int) (yyyymmdd / 10000), m = (int) (yyyymmdd / 100 % 100), d = (int) (yyyymmdd % 100);
    if (y < 1601 || y > 9999 || m < 1 || m > 12 || d < 1) return null;
    try { return LocalDate.of(y, m, d); } catch (Exception e) { return null; }
  }

  static BigDecimal num(byte[] p, int off, int digits, boolean signed) {
    return CobolRuntime.readDisplayDecimal(p, off, digits, 0, signed, false, false);
  }
  static void put(byte[] p, int off, int digits, boolean signed, long v) {
    CobolRuntime.writeDisplayDecimal(p, off, digits, 0, signed, false, false, BigDecimal.valueOf(v), false);
  }
  static boolean numericText(byte[] p, int off, int len) {
    for (int i = off; i < off + len; i++) if (p[i] < '0' || p[i] > '9') return false;
    return true;
  }

  static void call(byte[] p, HostEnv env) {
    String fn = new String(p, 0, 4, java.nio.charset.StandardCharsets.ISO_8859_1);
    put(p, 41, 2, false, 0);
    put(p, 25, 8, false, 0);
    put(p, 33, 7, true, 0);
    p[40] = ' ';
    LocalDate d1 = numericText(p, 4, 8) ? parse(num(p, 4, 8, false).longValue()) : null;
    if (!fn.equals("VALD") && d1 == null) { put(p, 41, 2, false, 8); return; }
    switch (fn) {
      case "VALD": p[40] = (byte) (d1 != null ? 'Y' : 'N'); break;
      case "ADDD": {
        LocalDate r = d1.plusDays(num(p, 20, 5, true).longValue());
        put(p, 25, 8, false, Long.parseLong(r.format(java.time.format.DateTimeFormatter.BASIC_ISO_DATE)));
        break;
      }
      case "DIFF": {
        LocalDate d2 = numericText(p, 12, 8) ? parse(num(p, 12, 8, false).longValue()) : null;
        if (d2 == null) { put(p, 41, 2, false, 8); break; }
        put(p, 33, 7, true, d2.toEpochDay() - d1.toEpochDay());
        break;
      }
      default: env.unhandled("FaithfulDateutil.java", 0, "DATEUTIL function not modeled: " + fn);
    }
  }
}
