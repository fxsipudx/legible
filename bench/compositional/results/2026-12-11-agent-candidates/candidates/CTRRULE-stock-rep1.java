import java.math.BigDecimal;

/**
 * Currency Transaction Report determination, translated from CTRRULE.
 * The program operates directly on the fixed-width COBOL linkage bytes.
 */
public class CandidateProgram implements ProgramContract {
  private static final BigDecimal CTR_THRESHOLD = new BigDecimal("10000.00");
  private static final int FILING_DAYS = 15;

  private static final int BUSINESS_DATE = 0;
  private static final int CUST_TYPE = 18;
  private static final int EXEMPT_FLAG = 19;
  private static final int MSB_FLAG = 20;
  private static final int ITEM_COUNT = 21;
  private static final int ITEMS = 24;
  private static final int ITEM_STRIDE = 26;
  private static final int ITEM_ACCT = 0;
  private static final int ITEM_DR_CR = 12;
  private static final int ITEM_AMOUNT = 13;
  private static final int ITEM_BRANCH = 21;

  private static final int CASH_IN_TOTAL = 2624;
  private static final int CASH_OUT_TOTAL = 2632;
  private static final int CASH_IN_COUNT = 2640;
  private static final int CASH_OUT_COUNT = 2643;
  private static final int CTR_REQUIRED = 2646;
  private static final int CASH_IN_REPORTABLE = 2647;
  private static final int CASH_OUT_REPORTABLE = 2648;
  private static final int OVER_THRESHOLD = 2649;
  private static final int AGGREGATED = 2650;
  private static final int MULTI_BRANCH = 2651;
  private static final int EXEMPT_STATUS = 2652;
  private static final int REVIEW_FLAG = 2653;
  private static final int REVIEW_NOTE = 2654;
  private static final int FILING_DUE_DATE = 2714;
  private static final int ACCOUNT_COUNT = 2722;
  private static final int DECISION_TEXT = 2724;
  private static final int PARM_RETURN_CODE = 2784;

  private byte[] parms;

  @Override
  public void execute(ProgramContext ctx) {
    parms = ctx.arg(0, "CTR-RULE-PARMS", 2786);

    initialise(ctx);
    if (unsignedDisplay(PARM_RETURN_CODE, 2).intValue() == 0) {
      aggregateCash();
      applyThreshold();
      applyExemption();
      setFilingDate(ctx);
    }
  }

  private void initialise(ProgramContext ctx) {
    writeUnsignedDisplay(PARM_RETURN_CODE, 2, BigDecimal.ZERO);
    writePacked(CASH_IN_TOTAL, BigDecimal.ZERO);
    writePacked(CASH_OUT_TOTAL, BigDecimal.ZERO);
    writeUnsignedDisplay(CASH_IN_COUNT, 3, BigDecimal.ZERO);
    writeUnsignedDisplay(CASH_OUT_COUNT, 3, BigDecimal.ZERO);
    writeUnsignedDisplay(FILING_DUE_DATE, 8, BigDecimal.ZERO);
    writeUnsignedDisplay(ACCOUNT_COUNT, 2, BigDecimal.ZERO);

    writeAlpha(CTR_REQUIRED, 1, "N");
    writeAlpha(CASH_IN_REPORTABLE, 1, "N");
    writeAlpha(CASH_OUT_REPORTABLE, 1, "N");
    writeAlpha(OVER_THRESHOLD, 1, "N");
    writeAlpha(AGGREGATED, 1, "N");
    writeAlpha(MULTI_BRANCH, 1, "N");
    writeAlpha(REVIEW_FLAG, 1, "N");
    writeAlpha(EXEMPT_STATUS, 1, "N");
    writeAlpha(REVIEW_NOTE, 60, "");
    writeAlpha(DECISION_TEXT, 60, "");

    int itemCount = unsignedDisplay(ITEM_COUNT, 3).intValue();
    if (itemCount == 0 || itemCount > 100) {
      writeUnsignedDisplay(PARM_RETURN_CODE, 2, new BigDecimal("12"));
      writeAlpha(DECISION_TEXT, 60, "INVALID ITEM COUNT");
      return;
    }

    byte[] dateParms = initialisedDateParms();
    CobolRuntime.writeAlpha(dateParms, 0, 4, "VALD");
    CobolRuntime.copyBytesPadded(parms, BUSINESS_DATE, dateParms, 4, 8);
    ctx.env.call("DATEUTIL", dateParms);
    if (!"Y".equals(CobolRuntime.readAlpha(dateParms, 40, 1))) {
      writeUnsignedDisplay(PARM_RETURN_CODE, 2, new BigDecimal("12"));
      writeAlpha(DECISION_TEXT, 60, "INVALID BUSINESS DATE");
    }
  }

  private void aggregateCash() {
    int itemCount = unsignedDisplay(ITEM_COUNT, 3).intValue();
    String[] branches = new String[100];
    String[] accounts = new String[100];
    int branchCount = 0;

    for (int item = 0; item < itemCount; item++) {
      int base = ITEMS + item * ITEM_STRIDE;
      String direction = CobolRuntime.readAlpha(parms, base + ITEM_DR_CR, 1);
      BigDecimal amount = readPacked(base + ITEM_AMOUNT);

      if ("C".equals(direction)) {
        writePacked(CASH_IN_TOTAL, readPacked(CASH_IN_TOTAL).add(amount));
        incrementUnsignedDisplay(CASH_IN_COUNT, 3);
      } else if ("D".equals(direction)) {
        writePacked(CASH_OUT_TOTAL, readPacked(CASH_OUT_TOTAL).add(amount));
        incrementUnsignedDisplay(CASH_OUT_COUNT, 3);
      } else {
        writeUnsignedDisplay(PARM_RETURN_CODE, 2, new BigDecimal("4"));
      }

      String branch = CobolRuntime.readAlpha(parms, base + ITEM_BRANCH, 5);
      if (!contains(branches, branchCount, branch)) {
        branches[branchCount] = branch;
        branchCount++;
      }

      String account = CobolRuntime.readAlpha(parms, base + ITEM_ACCT, 12);
      int accountCount = unsignedDisplay(ACCOUNT_COUNT, 2).intValue();
      if (!contains(accounts, accountCount, account)) {
        accountCount = (accountCount + 1) % 100;
        writeUnsignedDisplay(ACCOUNT_COUNT, 2, BigDecimal.valueOf(accountCount));
        if (accountCount > 0 && accountCount <= accounts.length) {
          accounts[accountCount - 1] = account;
        }
      }
    }

    if (branchCount > 1) {
      writeAlpha(MULTI_BRANCH, 1, "Y");
    }
  }

  private void applyThreshold() {
    boolean cashInReportable = readPacked(CASH_IN_TOTAL).compareTo(CTR_THRESHOLD) > 0;
    boolean cashOutReportable = readPacked(CASH_OUT_TOTAL).compareTo(CTR_THRESHOLD) > 0;

    if (cashInReportable) {
      writeAlpha(CASH_IN_REPORTABLE, 1, "Y");
      if (unsignedDisplay(CASH_IN_COUNT, 3).intValue() > 1) {
        writeAlpha(AGGREGATED, 1, "Y");
      }
    }
    if (cashOutReportable) {
      writeAlpha(CASH_OUT_REPORTABLE, 1, "Y");
      if (unsignedDisplay(CASH_OUT_COUNT, 3).intValue() > 1) {
        writeAlpha(AGGREGATED, 1, "Y");
      }
    }

    if (cashInReportable && cashOutReportable) {
      writeAlpha(OVER_THRESHOLD, 1, "Y");
      writeAlpha(CTR_REQUIRED, 1, "Y");
      writeAlpha(DECISION_TEXT, 60, "CASH IN AND CASH OUT EACH EXCEED $10,000");
    } else if (cashInReportable) {
      writeAlpha(OVER_THRESHOLD, 1, "Y");
      writeAlpha(CTR_REQUIRED, 1, "Y");
      writeAlpha(DECISION_TEXT, 60, "CASH IN EXCEEDS $10,000");
    } else if (cashOutReportable) {
      writeAlpha(OVER_THRESHOLD, 1, "Y");
      writeAlpha(CTR_REQUIRED, 1, "Y");
      writeAlpha(DECISION_TEXT, 60, "CASH OUT EXCEEDS $10,000");
    } else {
      writeAlpha(DECISION_TEXT, 60, "BELOW CTR THRESHOLD - NOT REPORTABLE");
    }
  }

  private void applyExemption() {
    boolean exempt = "Y".equals(CobolRuntime.readAlpha(parms, EXEMPT_FLAG, 1));
    boolean msb = "Y".equals(CobolRuntime.readAlpha(parms, MSB_FLAG, 1));
    boolean overThreshold = "Y".equals(CobolRuntime.readAlpha(parms, OVER_THRESHOLD, 1));

    if (exempt && msb) {
      writeAlpha(EXEMPT_STATUS, 1, "I");
      if (overThreshold) {
        writeAlpha(DECISION_TEXT, 60, "MSB INELIGIBLE FOR EXEMPTION - CTR FILED");
      }
      writeAlpha(REVIEW_FLAG, 1, "Y");
      writeAlpha(REVIEW_NOTE, 60, "REVOKE EXEMPTION - MSB IS INELIGIBLE");
    } else if (exempt) {
      writeAlpha(EXEMPT_STATUS, 1, "E");
      if (overThreshold) {
        writeAlpha(CTR_REQUIRED, 1, "N");
        writeAlpha(REVIEW_FLAG, 1, "Y");
        writeAlpha(DECISION_TEXT, 60, "EXEMPT PERSON - NO CTR (31 CFR 1020.315)");
        writeAlpha(REVIEW_NOTE, 60, "ANNUAL EXEMPTION REVIEW REQUIRED");
      }
    } else {
      writeAlpha(EXEMPT_STATUS, 1, "N");
    }
  }

  private void setFilingDate(ProgramContext ctx) {
    if (!"Y".equals(CobolRuntime.readAlpha(parms, CTR_REQUIRED, 1))) {
      return;
    }
    byte[] dateParms = initialisedDateParms();
    CobolRuntime.writeAlpha(dateParms, 0, 4, "ADDD");
    CobolRuntime.copyBytesPadded(parms, BUSINESS_DATE, dateParms, 4, 8);
    CobolRuntime.writeDisplayDecimal(dateParms, 20, 5, 0, true, false, false,
        BigDecimal.valueOf(FILING_DAYS), false);
    ctx.env.call("DATEUTIL", dateParms);
    CobolRuntime.copyBytesPadded(dateParms, 25, parms, FILING_DUE_DATE, 8);
  }

  private static byte[] initialisedDateParms() {
    byte[] dateParms = new byte[43];
    CobolRuntime.writeAlpha(dateParms, 0, 4, "");
    CobolRuntime.writeDisplayDecimal(dateParms, 4, 8, 0, false, false, false, BigDecimal.ZERO, false);
    CobolRuntime.writeDisplayDecimal(dateParms, 12, 8, 0, false, false, false, BigDecimal.ZERO, false);
    CobolRuntime.writeDisplayDecimal(dateParms, 20, 5, 0, true, false, false, BigDecimal.ZERO, false);
    CobolRuntime.writeDisplayDecimal(dateParms, 25, 8, 0, false, false, false, BigDecimal.ZERO, false);
    CobolRuntime.writeDisplayDecimal(dateParms, 33, 7, 0, true, false, false, BigDecimal.ZERO, false);
    CobolRuntime.writeAlpha(dateParms, 40, 1, "");
    CobolRuntime.writeDisplayDecimal(dateParms, 41, 2, 0, false, false, false, BigDecimal.ZERO, false);
    return dateParms;
  }

  private boolean contains(String[] values, int count, String sought) {
    for (int i = 0; i < count && i < values.length; i++) {
      if (sought.equals(values[i])) return true;
    }
    return false;
  }

  private BigDecimal readPacked(int offset) {
    return CobolRuntime.readComp3(parms, offset, 8, 15, 2, true);
  }

  private void writePacked(int offset, BigDecimal value) {
    CobolRuntime.writeComp3(parms, offset, 8, 15, 2, true, value, false);
  }

  private BigDecimal unsignedDisplay(int offset, int digits) {
    return CobolRuntime.readDisplayDecimal(parms, offset, digits, 0, false, false, false);
  }

  private void writeUnsignedDisplay(int offset, int digits, BigDecimal value) {
    CobolRuntime.writeDisplayDecimal(parms, offset, digits, 0, false, false, false, value, false);
  }

  private void incrementUnsignedDisplay(int offset, int digits) {
    writeUnsignedDisplay(offset, digits, unsignedDisplay(offset, digits).add(BigDecimal.ONE));
  }

  private void writeAlpha(int offset, int length, String value) {
    CobolRuntime.writeAlpha(parms, offset, length, value);
  }
}
