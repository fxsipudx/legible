import java.util.Set;

/**
 * General-ledger account derivation module.
 *
 * <p>The linkage area is byte-oriented COBOL storage. The private constants below use the
 * byte offsets from GLDPARM, while the derivation methods mirror the paragraphs of the
 * original program in structured Java form.</p>
 */
public class CandidateProgram implements ProgramContract {
  private static final String PARM_NAME = "GL-DERIVE-PARMS";
  private static final int PARM_LENGTH = 90;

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
  private static final int DEBIT_GL = 53;
  private static final int DEBIT_CC = 63;
  private static final int CREDIT_GL = 68;
  private static final int CREDIT_CC = 78;
  private static final int SUSPENSE_FLAG = 83;
  private static final int REASON_CODE = 84;
  private static final int RETURN_CODE = 88;

  private static final String SUSPENSE_GL = "2999";
  private static final String CENTRAL_CC = "90000";

  /** Account numbers in GLCHART, in their fixed-width PIC X(10) form. */
  private static final Set<String> CHART_ACCOUNTS = Set.of(
      chartAccount("1010"), chartAccount("1050"), chartAccount("1150"), chartAccount("1160"),
      chartAccount("1170"), chartAccount("1190"), chartAccount("1400"), chartAccount("1420"),
      chartAccount("1450"), chartAccount("2010"), chartAccount("2020"), chartAccount("2110"),
      chartAccount("2120"), chartAccount("2130"), chartAccount("2210"), chartAccount("2310"),
      chartAccount("2320"), chartAccount("2999"), chartAccount("3100"), chartAccount("4010"),
      chartAccount("4020"), chartAccount("4110"), chartAccount("4120"), chartAccount("4130"),
      chartAccount("4140"), chartAccount("4150"), chartAccount("4160"), chartAccount("4170"),
      chartAccount("4175"), chartAccount("4180"), chartAccount("4190"), chartAccount("5010"),
      chartAccount("5020"), chartAccount("5030"), chartAccount("5040"), chartAccount("5050"),
      chartAccount("5510"));

  private final byte[] parms = new byte[PARM_LENGTH];

  private boolean offsetMapped;

  private static String chartAccount(String account) {
    return (account + "          ").substring(0, 10);
  }

  @Override
  public void execute(ProgramContext ctx) {
    byte[] linkage = ctx.arg(0, PARM_NAME, PARM_LENGTH);
    ctx.returnCode = 0;
    System.arraycopy(linkage, 0, parms, 0, Math.min(PARM_LENGTH, linkage.length));

    clearOutputs();
    String function = field(FUNCTION, 1);
    if ("C".equals(function)) {
      deriveCategoryGl();
    } else if ("T".equals(function)) {
      deriveTransaction();
    } else {
      setReturnCode(12);
      write(REASON_CODE, 4, "EFUN");
    }

    System.arraycopy(parms, 0, linkage, 0, PARM_LENGTH);
  }

  private void deriveTransaction() {
    String debitCredit = field(DR_CR, 1);
    if (!"D".equals(debitCredit) && !"C".equals(debitCredit)) {
      setReturnCode(12);
      write(REASON_CODE, 4, "EDRC");
      return;
    }

    deriveCustomerGl();
    deriveOffsetGl();
    buildBalancedEntry();
  }

  /** Applies the book-transfer exception, then the normal category mapping. */
  private void deriveCustomerGl() {
    if ("DXFR".equals(field(TRAN_CODE, 4)) && "DD".equals(field(ACCT_CATEGORY, 2))) {
      writeAccount(CUST_GL, "2010");
    } else {
      deriveCategoryGl();
    }
  }

  /** Maps the deposit account category to its liability control account. */
  private void deriveCategoryGl() {
    switch (field(ACCT_CATEGORY, 2)) {
      case "DD":
        writeAccount(CUST_GL, "C".equals(field(OWNERSHIP_TYPE, 1)) ? "2020" : "2010");
        break;
      case "SV":
        writeAccount(CUST_GL, "2110");
        break;
      case "MM":
        writeAccount(CUST_GL, "2120");
        break;
      case "TD":
        writeAccount(CUST_GL, "2130");
        break;
      default:
        writeAccount(CUST_GL, SUSPENSE_GL);
        write(SUSPENSE_FLAG, 1, "Y");
        setReturnCode(4);
        write(REASON_CODE, 4, "SCAT");
    }
  }

  /** Derives the transaction-code offset account, including posting-program overrides. */
  private void deriveOffsetGl() {
    offsetMapped = true;
    switch (field(TRAN_CODE, 4)) {
      case "DCSH":
      case "WCSH":
      case "WATM":
        writeAccount(OFFSET_GL, "1010");
        break;
      case "DCHK":
      case "WCHK":
        writeAccount(OFFSET_GL, "1050");
        break;
      case "DACH":
      case "WACH":
        writeAccount(OFFSET_GL, "1150");
        break;
      case "DWIR":
      case "WWIR":
        writeAccount(OFFSET_GL, "1160");
        break;
      case "WPOS":
        writeAccount(OFFSET_GL, "1170");
        break;
      case "DXFR":
      case "WXFR":
      case "DSWP":
      case "WSWP":
      case "DMAT":
      case "WMAT":
        writeAccount(OFFSET_GL, "1190");
        break;
      case "DLON":
      case "WLNP":
        writeAccount(OFFSET_GL, "1400");
        break;
      case "DINT":
        deriveInterestExpenseGl();
        break;
      case "WFOD":
        writeAccount(OFFSET_GL, "4110");
        break;
      case "WFNS":
        writeAccount(OFFSET_GL, "4120");
        break;
      case "WFMN":
        writeAccount(OFFSET_GL, "4130");
        break;
      case "WFWR":
        writeAccount(OFFSET_GL, "4140");
        break;
      case "WFAN":
        writeAccount(OFFSET_GL, "4150");
        break;
      case "WFRD":
        writeAccount(OFFSET_GL, "4160");
        break;
      case "WFLT":
        writeAccount(OFFSET_GL, "4170");
        break;
      case "WPEN":
        writeAccount(OFFSET_GL, "4175");
        break;
      case "WFOT":
        writeAccount(OFFSET_GL, "4180");
        break;
      case "DRFD":
        writeAccount(OFFSET_GL, "4190");
        break;
      case "DCOF":
        writeAccount(OFFSET_GL, "5510");
        break;
      case "WESC":
        writeAccount(OFFSET_GL, "2310");
        break;
      case "WBWH":
        writeAccount(OFFSET_GL, "2320");
        break;
      case "ADJC":
      case "ADJD":
      case "DREV":
      default:
        offsetMapped = false;
    }

    applyOverrideGl();

    if (!offsetMapped) {
      writeAccount(OFFSET_GL, SUSPENSE_GL);
      write(SUSPENSE_FLAG, 1, "Y");
      setReturnCode(4);
      if (spaces(REASON_CODE, 4)) {
        write(REASON_CODE, 4, "STRC");
      }
    }

    boolean incomeOrExpense = startsWith(OFFSET_GL, '4') || startsWith(OFFSET_GL, '5');
    write(OFFSET_CC, 5, incomeOrExpense ? field(COST_CENTER, 5) : CENTRAL_CC);
  }

  /** A nonblank override wins only when it exists in the chart of accounts. */
  private void applyOverrideGl() {
    if (spaces(OVERRIDE_GL, 10)) {
      return;
    }
    String override = field(OVERRIDE_GL, 10);
    if (CHART_ACCOUNTS.contains(override)) {
      write(OFFSET_GL, 10, override);
      offsetMapped = true;
    } else {
      write(REASON_CODE, 4, "SOVR");
    }
  }

  /** Deposit interest expense is product-specific except for commercial ownership. */
  private void deriveInterestExpenseGl() {
    if ("C".equals(field(OWNERSHIP_TYPE, 1))) {
      writeAccount(OFFSET_GL, "5050");
      return;
    }
    switch (field(ACCT_CATEGORY, 2)) {
      case "DD":
        writeAccount(OFFSET_GL, "5010");
        break;
      case "SV":
        writeAccount(OFFSET_GL, "5020");
        break;
      case "MM":
        writeAccount(OFFSET_GL, "5030");
        break;
      case "TD":
        writeAccount(OFFSET_GL, "5040");
        break;
      default:
        offsetMapped = false;
    }
  }

  /** Arranges customer and offset sides into the balanced debit/credit entry. */
  private void buildBalancedEntry() {
    if ("D".equals(field(DR_CR, 1))) {
      copy(CUST_GL, DEBIT_GL, 10);
      write(DEBIT_CC, 5, field(COST_CENTER, 5));
      copy(OFFSET_GL, CREDIT_GL, 10);
      copy(OFFSET_CC, CREDIT_CC, 5);
    } else {
      copy(OFFSET_GL, DEBIT_GL, 10);
      copy(OFFSET_CC, DEBIT_CC, 5);
      copy(CUST_GL, CREDIT_GL, 10);
      write(CREDIT_CC, 5, field(COST_CENTER, 5));
    }
  }

  private void clearOutputs() {
    spacesTo(CUST_GL, 10);
    spacesTo(OFFSET_GL, 10);
    spacesTo(OFFSET_CC, 5);
    spacesTo(DEBIT_GL, 10);
    spacesTo(DEBIT_CC, 5);
    spacesTo(CREDIT_GL, 10);
    spacesTo(CREDIT_CC, 5);
    spacesTo(REASON_CODE, 4);
    write(SUSPENSE_FLAG, 1, "N");
    setReturnCode(0);
  }

  private String field(int offset, int length) {
    return CobolRuntime.readAlpha(parms, offset, length);
  }

  private void write(int offset, int length, String value) {
    CobolRuntime.writeAlpha(parms, offset, length, value);
  }

  private void writeAccount(int offset, String account) {
    write(offset, 10, account);
  }

  private void copy(int sourceOffset, int targetOffset, int length) {
    write(targetOffset, length, field(sourceOffset, length));
  }

  private boolean spaces(int offset, int length) {
    for (int i = offset; i < offset + length; i++) {
      if (parms[i] != (byte) ' ') {
        return false;
      }
    }
    return true;
  }

  private void spacesTo(int offset, int length) {
    CobolRuntime.fill(parms, offset, length, (byte) ' ');
  }

  private boolean startsWith(int offset, char ch) {
    return parms[offset] == (byte) ch;
  }

  private void setReturnCode(int value) {
    parms[RETURN_CODE] = (byte) ('0' + value / 10);
    parms[RETURN_CODE + 1] = (byte) ('0' + value % 10);
  }
}
