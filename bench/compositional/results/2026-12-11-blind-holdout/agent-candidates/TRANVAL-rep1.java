import java.math.BigDecimal;
import java.util.HashMap;
import java.util.Map;

/** Clean translation of the TRANVAL transaction edit rules. */
public class CandidateProgram implements ProgramContract {
  private static final int PARM_LEN = 119;

  private static final int TRAN_CODE = 0;
  private static final int AMOUNT = 4;
  private static final int CHANNEL = 12;
  private static final int EFFECTIVE_DATE = 15;
  private static final int BUSINESS_DATE = 23;
  private static final int ACCT_FOUND = 31;
  private static final int ACCT_STATUS = 32;
  private static final int ACCT_CATEGORY = 33;
  private static final int MATURITY_DATE = 35;
  private static final int GRACE_END_DATE = 43;
  private static final int PROD_FOUND = 51;
  private static final int PROD_CHECK_ALLOWED = 52;
  private static final int DAILY_WD_LIMIT = 53;
  private static final int DAILY_WD_USED = 59;
  private static final int ID_VERIFIED = 65;

  private static final int DR_CR = 66;
  private static final int CASH_FLAG = 67;
  private static final int REGD_FLAG = 68;
  private static final int CUST_INIT_FLAG = 69;
  private static final int POST_PRIORITY = 70;
  private static final int REACTIVATE_FLAG = 71;
  private static final int WD_LIMIT_FLAG = 72;
  private static final int REJECT_CODE = 73;
  private static final int REJECT_TEXT = 77;
  private static final int RETURN_CODE = 117;

  private static final BigDecimal MAX_BACK_CAL_DAYS = BigDecimal.valueOf(30);
  private static final BigDecimal MAX_FUTURE_BUS_DAYS = BigDecimal.valueOf(5);

  private static final class TranSpec {
    final String drCr;
    final String cash;
    final String regd;
    final String customerInitiated;
    final int priority;

    TranSpec(String drCr, String cash, String regd, String customerInitiated, int priority) {
      this.drCr = drCr;
      this.cash = cash;
      this.regd = regd;
      this.customerInitiated = customerInitiated;
      this.priority = priority;
    }
  }

  private static final Map<String, TranSpec> TRAN_CODES = new HashMap<>();
  static {
    addTran("DCSH", "C", "Y", "N", "Y", 1);
    addTran("DCHK", "C", "N", "N", "Y", 1);
    addTran("DACH", "C", "N", "N", "Y", 1);
    addTran("DWIR", "C", "N", "N", "Y", 1);
    addTran("DXFR", "C", "N", "N", "Y", 1);
    addTran("DINT", "C", "N", "N", "N", 2);
    addTran("DREV", "C", "N", "N", "N", 1);
    addTran("DLON", "C", "N", "N", "N", 1);
    addTran("DSWP", "C", "N", "N", "N", 2);
    addTran("DRFD", "C", "N", "N", "N", 2);
    addTran("DCOF", "C", "N", "N", "N", 2);
    addTran("ADJC", "C", "N", "N", "N", 2);
    addTran("DMAT", "C", "N", "N", "N", 2);
    addTran("WCSH", "D", "Y", "N", "Y", 4);
    addTran("WATM", "D", "Y", "N", "Y", 4);
    addTran("WCHK", "D", "N", "Y", "Y", 6);
    addTran("WACH", "D", "N", "Y", "Y", 5);
    addTran("WWIR", "D", "N", "Y", "Y", 3);
    addTran("WXFR", "D", "N", "Y", "Y", 5);
    addTran("WPOS", "D", "N", "Y", "Y", 4);
    addTran("WLNP", "D", "N", "N", "Y", 5);
    addTran("WSWP", "D", "N", "N", "N", 8);
    addTran("WPEN", "D", "N", "N", "N", 8);
    addTran("WBWH", "D", "N", "N", "N", 8);
    addTran("WMAT", "D", "N", "N", "N", 8);
    addTran("WESC", "D", "N", "N", "N", 9);
    addTran("ADJD", "D", "N", "N", "N", 7);
    addTran("WFOD", "D", "N", "N", "N", 9);
    addTran("WFNS", "D", "N", "N", "N", 9);
    addTran("WFMN", "D", "N", "N", "N", 9);
    addTran("WFWR", "D", "N", "N", "N", 9);
    addTran("WFAN", "D", "N", "N", "N", 9);
    addTran("WFRD", "D", "N", "N", "N", 9);
    addTran("WFLT", "D", "N", "N", "N", 9);
    addTran("WFOT", "D", "N", "N", "N", 9);
  }

  private static void addTran(String code, String drCr, String cash, String regd,
      String customerInitiated, int priority) {
    TRAN_CODES.put(code, new TranSpec(drCr, cash, regd, customerInitiated, priority));
  }

  private static final Map<String, String[]> CHANNEL_RULES = new HashMap<>();
  static {
    CHANNEL_RULES.put("DCSH", channels("BRN", "ATM"));
    CHANNEL_RULES.put("DCHK", channels("BRN", "ATM", "MOB", "BAT"));
    CHANNEL_RULES.put("DACH", channels("ACH", "SDA", "BAT"));
    CHANNEL_RULES.put("DWIR", channels("WIR", "BAT", "BRN"));
    CHANNEL_RULES.put("DXFR", channels("***"));
    CHANNEL_RULES.put("DINT", channels("BAT"));
    CHANNEL_RULES.put("DREV", channels("BAT", "BRN"));
    CHANNEL_RULES.put("DLON", channels("BAT", "BRN", "ONL"));
    CHANNEL_RULES.put("DSWP", channels("BAT"));
    CHANNEL_RULES.put("DRFD", channels("BAT", "BRN", "ONL"));
    CHANNEL_RULES.put("DCOF", channels("BAT"));
    CHANNEL_RULES.put("ADJC", channels("BAT", "BRN"));
    CHANNEL_RULES.put("DMAT", channels("BAT"));
    CHANNEL_RULES.put("WCSH", channels("BRN", "ATM"));
    CHANNEL_RULES.put("WATM", channels("ATM"));
    CHANNEL_RULES.put("WCHK", channels("BAT"));
    CHANNEL_RULES.put("WACH", channels("ACH", "SDA", "BAT"));
    CHANNEL_RULES.put("WWIR", channels("WIR", "BRN", "ONL", "API", "BAT"));
    CHANNEL_RULES.put("WXFR", channels("***"));
    CHANNEL_RULES.put("WPOS", channels("POS"));
    CHANNEL_RULES.put("WLNP", channels("***"));
    CHANNEL_RULES.put("WSWP", channels("BAT"));
    CHANNEL_RULES.put("WPEN", channels("BAT", "BRN"));
    CHANNEL_RULES.put("WBWH", channels("BAT"));
    CHANNEL_RULES.put("WMAT", channels("BAT", "BRN"));
    CHANNEL_RULES.put("WESC", channels("BAT"));
    CHANNEL_RULES.put("ADJD", channels("BAT", "BRN"));
    CHANNEL_RULES.put("WFOD", channels("BAT"));
    CHANNEL_RULES.put("WFNS", channels("BAT"));
    CHANNEL_RULES.put("WFMN", channels("BAT", "BRN"));
    CHANNEL_RULES.put("WFWR", channels("BAT", "BRN", "WIR", "ONL"));
    CHANNEL_RULES.put("WFAN", channels("BAT"));
    CHANNEL_RULES.put("WFRD", channels("BAT"));
    CHANNEL_RULES.put("WFLT", channels("BAT"));
    CHANNEL_RULES.put("WFOT", channels("BAT", "BRN", "ONL"));
  }

  private static String[] channels(String... values) {
    return values;
  }

  private static final String[] TD_DEBIT_CODES = {"WPEN", "WMAT", "WBWH", "ADJD"};
  private static final String[] TD_CREDIT_CODES = {"DINT", "DMAT", "DREV", "ADJC"};

  @Override
  public void execute(ProgramContext ctx) {
    byte[] parms = ctx.arg(0, "TRANVAL-PARMS", PARM_LEN);

    initialiseOutput(parms);
    editTranCode(parms);
    if (noReject(parms)) editAmount(parms);
    if (noReject(parms)) editAccountAndProduct(parms);
    if (noReject(parms)) editEffectiveDate(ctx, parms);
    if (noReject(parms)) editChannel(parms);
    if (noReject(parms)) editAccountStatus(parms);
    if (noReject(parms)) editTimeDeposit(parms);
    if (noReject(parms)) editChecks(parms);
    if (noReject(parms)) editDailyLimit(parms);

    if (noReject(parms)) {
      writeDisplayNumeric(parms, RETURN_CODE, 2, BigDecimal.ZERO);
    } else if (readDisplayNumeric(parms, RETURN_CODE, 2).signum() == 0) {
      writeDisplayNumeric(parms, RETURN_CODE, 2, BigDecimal.valueOf(8));
    }
    ctx.returnCode = 0;
  }

  private static void initialiseOutput(byte[] p) {
    CobolRuntime.writeAlpha(p, DR_CR, 1, " ");
    CobolRuntime.writeAlpha(p, CASH_FLAG, 1, " ");
    CobolRuntime.writeAlpha(p, REGD_FLAG, 1, " ");
    CobolRuntime.writeAlpha(p, CUST_INIT_FLAG, 1, " ");
    CobolRuntime.writeAlpha(p, REJECT_CODE, 4, " ");
    CobolRuntime.writeAlpha(p, REJECT_TEXT, 40, " ");
    CobolRuntime.writeAlpha(p, REACTIVATE_FLAG, 1, "N");
    CobolRuntime.writeAlpha(p, WD_LIMIT_FLAG, 1, "N");
    writeDisplayNumeric(p, POST_PRIORITY, 1, BigDecimal.ZERO);
    writeDisplayNumeric(p, RETURN_CODE, 2, BigDecimal.ZERO);
  }

  private static void editTranCode(byte[] p) {
    TranSpec spec = TRAN_CODES.get(alpha(p, TRAN_CODE, 4));
    if (spec == null) {
      reject(p, "TCIN", "INVALID TRANSACTION CODE");
      return;
    }
    CobolRuntime.writeAlpha(p, DR_CR, 1, spec.drCr);
    CobolRuntime.writeAlpha(p, CASH_FLAG, 1, spec.cash);
    CobolRuntime.writeAlpha(p, REGD_FLAG, 1, spec.regd);
    CobolRuntime.writeAlpha(p, CUST_INIT_FLAG, 1, spec.customerInitiated);
    writeDisplayNumeric(p, POST_PRIORITY, 1, BigDecimal.valueOf(spec.priority));
  }

  private static void editAmount(byte[] p) {
    if (amount(p).signum() <= 0) {
      reject(p, "AMT0", "AMOUNT MUST BE GREATER THAN ZERO");
    }
  }

  private static void editAccountAndProduct(byte[] p) {
    if (!"Y".equals(alpha(p, ACCT_FOUND, 1))) {
      reject(p, "ACNF", "ACCOUNT NOT ON FILE");
    } else if (!"Y".equals(alpha(p, PROD_FOUND, 1))) {
      reject(p, "PRNF", "PRODUCT NOT ON FILE");
    }
  }

  private static void editEffectiveDate(ProgramContext ctx, byte[] p) {
    byte[] dateParms = initializedDateParms();
    CobolRuntime.writeAlpha(dateParms, 0, 4, "VALD");
    CobolRuntime.copyBytesPadded(p, EFFECTIVE_DATE, dateParms, 4, 8);
    ctx.env.call("DATEUTIL", dateParms);
    if (!"Y".equals(alpha(dateParms, 40, 1))) {
      reject(p, "EDIV", "EFFECTIVE DATE INVALID");
      return;
    }

    dateParms = initializedDateParms();
    CobolRuntime.writeAlpha(dateParms, 0, 4, "ADDB");
    CobolRuntime.copyBytesPadded(p, BUSINESS_DATE, dateParms, 4, 8);
    writeSignedDisplayNumeric(dateParms, 20, 5, MAX_FUTURE_BUS_DAYS);
    ctx.env.call("DATEUTIL", dateParms);
    if (readDisplayNumeric(dateParms, 41, 2).signum() != 0) {
      writeDisplayNumeric(p, RETURN_CODE, 2, BigDecimal.valueOf(12));
      reject(p, "EDIV", "BUSINESS DATE INVALID");
      return;
    }

    BigDecimal maxFutureDate = readDisplayNumeric(dateParms, 25, 8);
    if (readDisplayNumeric(p, EFFECTIVE_DATE, 8).compareTo(maxFutureDate) > 0) {
      reject(p, "EDFT", "EFFECTIVE DATE TOO FAR IN FUTURE");
      return;
    }

    if ("ADJ".equals(alpha(p, TRAN_CODE, 3))) {
      return;
    }

    dateParms = initializedDateParms();
    CobolRuntime.writeAlpha(dateParms, 0, 4, "DIFF");
    CobolRuntime.copyBytesPadded(p, EFFECTIVE_DATE, dateParms, 4, 8);
    CobolRuntime.copyBytesPadded(p, BUSINESS_DATE, dateParms, 12, 8);
    ctx.env.call("DATEUTIL", dateParms);
    BigDecimal daysBack = readSignedDisplayNumeric(dateParms, 33, 7);
    if (daysBack.compareTo(MAX_BACK_CAL_DAYS) > 0) {
      reject(p, "EDBK", "EFFECTIVE DATE BACK-DATED OVER 30 DAYS");
    }
  }

  private static byte[] initializedDateParms() {
    byte[] dateParms = new byte[43];
    CobolRuntime.writeAlpha(dateParms, 0, 43, " ");
    writeDisplayNumeric(dateParms, 4, 8, BigDecimal.ZERO);
    writeDisplayNumeric(dateParms, 12, 8, BigDecimal.ZERO);
    writeSignedDisplayNumeric(dateParms, 20, 5, BigDecimal.ZERO);
    writeDisplayNumeric(dateParms, 25, 8, BigDecimal.ZERO);
    writeSignedDisplayNumeric(dateParms, 33, 7, BigDecimal.ZERO);
    writeDisplayNumeric(dateParms, 41, 2, BigDecimal.ZERO);
    return dateParms;
  }

  private static void editChannel(byte[] p) {
    String[] permitted = CHANNEL_RULES.get(alpha(p, TRAN_CODE, 4));
    boolean allowed = true;
    if (permitted != null) {
      allowed = false;
      String channel = alpha(p, CHANNEL, 3);
      for (String value : permitted) {
        if ("***".equals(value) || value.equals(channel)) {
          allowed = true;
        }
      }
    }
    if (!allowed) {
      reject(p, "CHNL", "CODE " + alpha(p, TRAN_CODE, 4)
          + " NOT ALLOWED ON CHANNEL " + alpha(p, CHANNEL, 3));
    }
  }

  private static void editAccountStatus(byte[] p) {
    String status = alpha(p, ACCT_STATUS, 1);
    if ("A".equals(status)) {
      return;
    }
    if ("C".equals(status)) {
      reject(p, "ACLS", "ACCOUNT CLOSED");
    } else if ("F".equals(status)) {
      if (!"DREV".equals(alpha(p, TRAN_CODE, 4))) {
        reject(p, "AFRZ", "ACCOUNT FROZEN");
      }
    } else if ("R".equals(status)) {
      if ("D".equals(alpha(p, DR_CR, 1)) && "Y".equals(alpha(p, CUST_INIT_FLAG, 1))) {
        reject(p, "ARST", "ACCOUNT RESTRICTED - NO DEBITS");
      }
    } else if ("D".equals(status)) {
      dormantRules(p);
    } else if ("E".equals(status)) {
      reject(p, "AESC", "ACCOUNT ESCHEATED TO STATE");
    } else if ("X".equals(status)) {
      if ("D".equals(alpha(p, DR_CR, 1))) {
        reject(p, "ACOF", "ACCOUNT CHARGED OFF - CREDITS ONLY");
      }
    } else if ("P".equals(status)) {
      if ("D".equals(alpha(p, DR_CR, 1))) {
        reject(p, "APND", "ACCOUNT PENDING OPEN - CREDITS ONLY");
      }
    } else {
      reject(p, "ACLS", "ACCOUNT STATUS UNKNOWN");
    }
  }

  private static void dormantRules(byte[] p) {
    if ("C".equals(alpha(p, DR_CR, 1))) {
      if ("Y".equals(alpha(p, CUST_INIT_FLAG, 1))) {
        CobolRuntime.writeAlpha(p, REACTIVATE_FLAG, 1, "Y");
      }
      return;
    }
    if ("BRN".equals(alpha(p, CHANNEL, 3)) && "Y".equals(alpha(p, ID_VERIFIED, 1))) {
      CobolRuntime.writeAlpha(p, REACTIVATE_FLAG, 1, "Y");
    } else if ("Y".equals(alpha(p, CUST_INIT_FLAG, 1))) {
      reject(p, "ADRM", "DORMANT - VISIT BRANCH WITH ID");
    }
  }

  private static void editTimeDeposit(byte[] p) {
    if (!"TD".equals(alpha(p, ACCT_CATEGORY, 2))) {
      return;
    }
    String tranCode = alpha(p, TRAN_CODE, 4);
    boolean codeOk = false;
    if ("D".equals(alpha(p, DR_CR, 1))) {
      for (String allowed : TD_DEBIT_CODES) {
        if (allowed.equals(tranCode)) codeOk = true;
      }
      if (!codeOk && "WXFR".equals(tranCode)
          && numericDate(p, MATURITY_DATE).signum() > 0
          && numericDate(p, BUSINESS_DATE).compareTo(numericDate(p, MATURITY_DATE)) >= 0
          && numericDate(p, BUSINESS_DATE).compareTo(numericDate(p, GRACE_END_DATE)) <= 0) {
        codeOk = true;
      }
      if (!codeOk) {
        reject(p, "TDDR", "TIME DEPOSIT - DEBIT NOT PERMITTED");
      }
    } else {
      for (String allowed : TD_CREDIT_CODES) {
        if (allowed.equals(tranCode)) codeOk = true;
      }
      if (!codeOk
          && numericDate(p, GRACE_END_DATE).signum() > 0
          && numericDate(p, BUSINESS_DATE).compareTo(numericDate(p, GRACE_END_DATE)) <= 0) {
        codeOk = true;
      }
      if (!codeOk) {
        reject(p, "TDCR", "TIME DEPOSIT - NO ADDITIONAL DEPOSITS");
      }
    }
  }

  private static void editChecks(byte[] p) {
    if ("WCHK".equals(alpha(p, TRAN_CODE, 4))
        && !"Y".equals(alpha(p, PROD_CHECK_ALLOWED, 1))) {
      reject(p, "NCHK", "CHECKS NOT PERMITTED ON THIS PRODUCT");
    }
  }

  private static void editDailyLimit(byte[] p) {
    boolean limited = "WATM".equals(alpha(p, TRAN_CODE, 4))
        || ("WCSH".equals(alpha(p, TRAN_CODE, 4)) && "ATM".equals(alpha(p, CHANNEL, 3)));
    if (!limited) {
      return;
    }
    CobolRuntime.writeAlpha(p, WD_LIMIT_FLAG, 1, "Y");
    BigDecimal limit = CobolRuntime.readComp3(p, DAILY_WD_LIMIT, 6, 11, 2, true);
    if (limit.signum() > 0) {
      BigDecimal used = CobolRuntime.readComp3(p, DAILY_WD_USED, 6, 11, 2, true);
      byte[] projectedBytes = new byte[7];
      CobolRuntime.writeComp3(projectedBytes, 0, 7, 13, 2, true, used.add(amount(p)), false);
      BigDecimal projected = CobolRuntime.readComp3(projectedBytes, 0, 7, 13, 2, true);
      if (projected.compareTo(limit) > 0) {
        reject(p, "DWLM", "DAILY WITHDRAWAL LIMIT EXCEEDED");
      }
    }
  }

  private static BigDecimal amount(byte[] p) {
    return CobolRuntime.readComp3(p, AMOUNT, 8, 15, 2, true);
  }

  private static BigDecimal numericDate(byte[] p, int offset) {
    return readDisplayNumeric(p, offset, 8);
  }

  private static boolean noReject(byte[] p) {
    return "    ".equals(alpha(p, REJECT_CODE, 4));
  }

  private static void reject(byte[] p, String code, String text) {
    CobolRuntime.writeAlpha(p, REJECT_CODE, 4, code);
    CobolRuntime.writeAlpha(p, REJECT_TEXT, 40, text);
  }

  private static String alpha(byte[] memory, int offset, int length) {
    return CobolRuntime.readAlpha(memory, offset, length);
  }

  private static BigDecimal readDisplayNumeric(byte[] memory, int offset, int digits) {
    return CobolRuntime.readDisplayDecimal(memory, offset, digits, 0, false, false, false);
  }

  private static BigDecimal readSignedDisplayNumeric(byte[] memory, int offset, int digits) {
    return CobolRuntime.readDisplayDecimal(memory, offset, digits, 0, true, false, false);
  }

  private static void writeDisplayNumeric(byte[] memory, int offset, int digits, BigDecimal value) {
    CobolRuntime.writeDisplayDecimal(memory, offset, digits, 0, false, false, false, value, false);
  }

  private static void writeSignedDisplayNumeric(byte[] memory, int offset, int digits, BigDecimal value) {
    CobolRuntime.writeDisplayDecimal(memory, offset, digits, 0, true, false, false, value, false);
  }
}
