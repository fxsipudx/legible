import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.HashSet;
import java.util.Set;

public class CandidateProgram implements ProgramContract {
  private static final int FUNCTION = 0;
  private static final int TRAN_CODE = 1;
  private static final int DR_CR = 5;
  private static final int ACCT_CATEGORY = 10;
  private static final int OWNERSHIP_TYPE = 12;
  private static final int COST_CENTER = 13;
  private static final int OVERRIDE_GL = 18;
  private static final int CUST_GL = 28;
  private static final int OFFSET_GL = 38;
  private static final int OFFSET_CC = 48;
  private static final int OUTPUT_START = 28;
  private static final int OUTPUT_END_EXCLUSIVE = 90;
  private static final int DEBIT_GL = 53;
  private static final int DEBIT_CC = 63;
  private static final int CREDIT_GL = 68;
  private static final int CREDIT_CC = 78;
  private static final int SUSPENSE_FLAG = 83;
  private static final int REASON_CODE = 84;
  private static final int RETURN_CODE = 88;

  private static final String SUSPENSE_GL = "2999";
  private static final String CENTRAL_COST_CENTER = "90000";

  private static final Set<String> CHART_OF_ACCOUNTS = new HashSet<>(Arrays.asList(
      account("1010"), account("1050"), account("1150"), account("1160"), account("1170"),
      account("1190"), account("1400"), account("1420"), account("1450"), account("2010"),
      account("2020"), account("2110"), account("2120"), account("2130"), account("2210"),
      account("2310"), account("2320"), account("2999"), account("3100"), account("4010"),
      account("4020"), account("4110"), account("4120"), account("4130"), account("4140"),
      account("4150"), account("4160"), account("4170"), account("4175"), account("4180"),
      account("4190"), account("5010"), account("5020"), account("5030"), account("5040"),
      account("5050"), account("5510")));

  @Override
  public void execute(ProgramContext ctx) {
    byte[] parms = ctx.arg(0, "GL-DERIVE-PARMS", 90);
    initializeOutputs(parms);

    if (byteEquals(parms, FUNCTION, 'C')) {
      deriveCategoryGl(parms);
    } else if (byteEquals(parms, FUNCTION, 'T')) {
      if (!byteEquals(parms, DR_CR, 'D') && !byteEquals(parms, DR_CR, 'C')) {
        setReturnCode(parms, 12);
        writeAlpha(parms, REASON_CODE, 4, "EDRC");
      } else {
        deriveCustomerGl(parms);
        deriveOffsetGl(parms);
        buildBalancedEntry(parms);
      }
    } else {
      setReturnCode(parms, 12);
      writeAlpha(parms, REASON_CODE, 4, "EFUN");
    }
  }

  private static void initializeOutputs(byte[] parms) {
    CobolRuntime.fill(parms, OUTPUT_START, OUTPUT_END_EXCLUSIVE - OUTPUT_START, (byte) ' ');
    writeAlpha(parms, SUSPENSE_FLAG, 1, "N");
    writeAlpha(parms, RETURN_CODE, 2, "00");
  }

  private static void deriveCustomerGl(byte[] parms) {
    if ("DXFR".equals(alpha(parms, TRAN_CODE, 4))
        && "DD".equals(alpha(parms, ACCT_CATEGORY, 2))) {
      writeAlpha(parms, CUST_GL, 10, "2010");
      return;
    }
    deriveCategoryGl(parms);
  }

  private static void deriveCategoryGl(byte[] parms) {
    switch (alpha(parms, ACCT_CATEGORY, 2)) {
      case "DD":
        writeAlpha(parms, CUST_GL, 10,
            byteEquals(parms, OWNERSHIP_TYPE, 'C') ? "2020" : "2010");
        break;
      case "SV":
        writeAlpha(parms, CUST_GL, 10, "2110");
        break;
      case "MM":
        writeAlpha(parms, CUST_GL, 10, "2120");
        break;
      case "TD":
        writeAlpha(parms, CUST_GL, 10, "2130");
        break;
      default:
        writeAlpha(parms, CUST_GL, 10, SUSPENSE_GL);
        writeAlpha(parms, SUSPENSE_FLAG, 1, "Y");
        setReturnCode(parms, 4);
        writeAlpha(parms, REASON_CODE, 4, "SCAT");
        break;
    }
  }

  private static void deriveOffsetGl(byte[] parms) {
    boolean mapped = mapTransactionOffset(parms);
    mapped = applyOverrideGl(parms, mapped);

    if (!mapped) {
      writeAlpha(parms, OFFSET_GL, 10, SUSPENSE_GL);
      writeAlpha(parms, SUSPENSE_FLAG, 1, "Y");
      setReturnCode(parms, 4);
      if (isSpaces(parms, REASON_CODE, 4)) {
        writeAlpha(parms, REASON_CODE, 4, "STRC");
      }
    }

    String firstDigit = alpha(parms, OFFSET_GL, 1);
    if ("4".equals(firstDigit) || "5".equals(firstDigit)) {
      copyBytes(parms, COST_CENTER, parms, OFFSET_CC, 5);
    } else {
      writeAlpha(parms, OFFSET_CC, 5, CENTRAL_COST_CENTER);
    }
  }

  private static boolean mapTransactionOffset(byte[] parms) {
    switch (alpha(parms, TRAN_CODE, 4)) {
      case "DCSH":
      case "WCSH":
      case "WATM":
        writeAlpha(parms, OFFSET_GL, 10, "1010");
        return true;
      case "DCHK":
      case "WCHK":
        writeAlpha(parms, OFFSET_GL, 10, "1050");
        return true;
      case "DACH":
      case "WACH":
        writeAlpha(parms, OFFSET_GL, 10, "1150");
        return true;
      case "DWIR":
      case "WWIR":
        writeAlpha(parms, OFFSET_GL, 10, "1160");
        return true;
      case "WPOS":
        writeAlpha(parms, OFFSET_GL, 10, "1170");
        return true;
      case "DXFR":
      case "WXFR":
      case "DSWP":
      case "WSWP":
      case "DMAT":
      case "WMAT":
        writeAlpha(parms, OFFSET_GL, 10, "1190");
        return true;
      case "DLON":
      case "WLNP":
        writeAlpha(parms, OFFSET_GL, 10, "1400");
        return true;
      case "DINT":
        return mapInterestExpense(parms);
      case "WFOD":
        writeAlpha(parms, OFFSET_GL, 10, "4110");
        return true;
      case "WFNS":
        writeAlpha(parms, OFFSET_GL, 10, "4120");
        return true;
      case "WFMN":
        writeAlpha(parms, OFFSET_GL, 10, "4130");
        return true;
      case "WFWR":
        writeAlpha(parms, OFFSET_GL, 10, "4140");
        return true;
      case "WFAN":
        writeAlpha(parms, OFFSET_GL, 10, "4150");
        return true;
      case "WFRD":
        writeAlpha(parms, OFFSET_GL, 10, "4160");
        return true;
      case "WFLT":
        writeAlpha(parms, OFFSET_GL, 10, "4170");
        return true;
      case "WPEN":
        writeAlpha(parms, OFFSET_GL, 10, "4175");
        return true;
      case "WFOT":
        writeAlpha(parms, OFFSET_GL, 10, "4180");
        return true;
      case "DRFD":
        writeAlpha(parms, OFFSET_GL, 10, "4190");
        return true;
      case "DCOF":
        writeAlpha(parms, OFFSET_GL, 10, "5510");
        return true;
      case "WESC":
        writeAlpha(parms, OFFSET_GL, 10, "2310");
        return true;
      case "WBWH":
        writeAlpha(parms, OFFSET_GL, 10, "2320");
        return true;
      default:
        return false;
    }
  }

  private static boolean mapInterestExpense(byte[] parms) {
    if (byteEquals(parms, OWNERSHIP_TYPE, 'C')) {
      writeAlpha(parms, OFFSET_GL, 10, "5050");
      return true;
    }
    switch (alpha(parms, ACCT_CATEGORY, 2)) {
      case "DD":
        writeAlpha(parms, OFFSET_GL, 10, "5010");
        return true;
      case "SV":
        writeAlpha(parms, OFFSET_GL, 10, "5020");
        return true;
      case "MM":
        writeAlpha(parms, OFFSET_GL, 10, "5030");
        return true;
      case "TD":
        writeAlpha(parms, OFFSET_GL, 10, "5040");
        return true;
      default:
        return false;
    }
  }

  private static boolean applyOverrideGl(byte[] parms, boolean mapped) {
    if (isSpaces(parms, OVERRIDE_GL, 10)) {
      return mapped;
    }

    String override = alpha(parms, OVERRIDE_GL, 10);
    if (CHART_OF_ACCOUNTS.contains(override)) {
      writeAlpha(parms, OFFSET_GL, 10, override);
      return true;
    }

    writeAlpha(parms, REASON_CODE, 4, "SOVR");
    return mapped;
  }

  private static void buildBalancedEntry(byte[] parms) {
    if (byteEquals(parms, DR_CR, 'D')) {
      copyBytes(parms, CUST_GL, parms, DEBIT_GL, 10);
      copyBytes(parms, COST_CENTER, parms, DEBIT_CC, 5);
      copyBytes(parms, OFFSET_GL, parms, CREDIT_GL, 10);
      copyBytes(parms, OFFSET_CC, parms, CREDIT_CC, 5);
    } else {
      copyBytes(parms, OFFSET_GL, parms, DEBIT_GL, 10);
      copyBytes(parms, OFFSET_CC, parms, DEBIT_CC, 5);
      copyBytes(parms, CUST_GL, parms, CREDIT_GL, 10);
      copyBytes(parms, COST_CENTER, parms, CREDIT_CC, 5);
    }
  }

  private static void setReturnCode(byte[] parms, int value) {
    writeAlpha(parms, RETURN_CODE, 2, String.format(java.util.Locale.ROOT, "%02d", value));
  }

  private static String account(String accountNumber) {
    return String.format(java.util.Locale.ROOT, "%-10s", accountNumber);
  }

  private static String alpha(byte[] memory, int offset, int length) {
    return new String(memory, offset, length, StandardCharsets.ISO_8859_1);
  }

  private static void writeAlpha(byte[] memory, int offset, int length, String value) {
    CobolRuntime.writeAlpha(memory, offset, length, value);
  }

  private static boolean byteEquals(byte[] memory, int offset, char expected) {
    return offset < memory.length && memory[offset] == (byte) expected;
  }

  private static boolean isSpaces(byte[] memory, int offset, int length) {
    for (int i = 0; i < length; i++) {
      if (memory[offset + i] != (byte) ' ') return false;
    }
    return true;
  }

  private static void copyBytes(byte[] source, int sourceOffset, byte[] target, int targetOffset, int length) {
    System.arraycopy(source, sourceOffset, target, targetOffset, length);
  }
}
