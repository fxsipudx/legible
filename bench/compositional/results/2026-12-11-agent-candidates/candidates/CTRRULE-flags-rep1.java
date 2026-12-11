import java.math.BigDecimal;

/** Clean translation of the CTRRULE business-rule module. */
public class CandidateProgram implements ProgramContract {
  private static final int PARM_LEN = 2786;

  private static final int BUSINESS_DATE = 0;
  private static final int CTR_EXEMPT_FLAG = 19;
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
  private static final int AGGREGATED_FLAG = 2650;
  private static final int MULTI_BRANCH_FLAG = 2651;
  private static final int EXEMPT_STATUS = 2652;
  private static final int EXEMPT_REVIEW_FLAG = 2653;
  private static final int EXEMPT_REVIEW_NOTE = 2654;
  private static final int FILING_DUE_DATE = 2714;
  private static final int ACCOUNT_COUNT = 2722;
  private static final int DECISION_TEXT = 2724;
  private static final int RETURN_CODE = 2784;

  private static final BigDecimal CTR_THRESHOLD = new BigDecimal("10000.00");
  private static final int FILING_DAYS = 15;

  private byte[] parms;
  private int branchCount;
  private final byte[][] branches = new byte[100][5];
  private final byte[][] accounts = new byte[100][12];

  @Override
  public void execute(ProgramContext ctx) {
    parms = ctx.arg(0, "CTR-RULE-PARMS", PARM_LEN);
    initialiseOutput(ctx);
    if (displayNumber(RETURN_CODE, 2) == 0) {
      aggregateCash();
      applyThreshold();
      applyExemption();
      setFilingDate(ctx);
    }
  }

  private void initialiseOutput(ProgramContext ctx) {
    writeDisplayNumber(RETURN_CODE, 2, 0);
    writePacked(CASH_IN_TOTAL, BigDecimal.ZERO);
    writePacked(CASH_OUT_TOTAL, BigDecimal.ZERO);
    writeDisplayNumber(CASH_IN_COUNT, 3, 0);
    writeDisplayNumber(CASH_OUT_COUNT, 3, 0);
    writeDisplayNumber(FILING_DUE_DATE, 8, 0);
    writeDisplayNumber(ACCOUNT_COUNT, 2, 0);
    writeChar(CTR_REQUIRED, 'N');
    writeChar(CASH_IN_REPORTABLE, 'N');
    writeChar(CASH_OUT_REPORTABLE, 'N');
    writeChar(OVER_THRESHOLD, 'N');
    writeChar(AGGREGATED_FLAG, 'N');
    writeChar(MULTI_BRANCH_FLAG, 'N');
    writeChar(EXEMPT_REVIEW_FLAG, 'N');
    writeChar(EXEMPT_STATUS, 'N');
    writeText(EXEMPT_REVIEW_NOTE, 60, "");
    writeText(DECISION_TEXT, 60, "");
    branchCount = 0;

    int itemCount = displayNumber(ITEM_COUNT, 3);
    if (itemCount == 0 || itemCount > 100) {
      writeDisplayNumber(RETURN_CODE, 2, 12);
      writeText(DECISION_TEXT, 60, "INVALID ITEM COUNT");
    } else if (!validBusinessDate(ctx)) {
      writeDisplayNumber(RETURN_CODE, 2, 12);
      writeText(DECISION_TEXT, 60, "INVALID BUSINESS DATE");
    }
  }

  private boolean validBusinessDate(ProgramContext ctx) {
    byte[] dateParms = initializedDateParms("VALD");
    copyBytes(parms, BUSINESS_DATE, dateParms, 4, 8);
    callDateUtil(ctx, dateParms);
    return byteAt(dateParms, 40) == 'Y';
  }

  private void aggregateCash() {
    int itemCount = displayNumber(ITEM_COUNT, 3);
    for (int itemIndex = 0; itemIndex < itemCount; itemIndex++) {
      int item = ITEMS + itemIndex * ITEM_STRIDE;
      char debitCredit = (char) byteAt(parms, item + ITEM_DR_CR);
      BigDecimal amount = readPacked(item + ITEM_AMOUNT);
      if (debitCredit == 'C') {
        writePacked(CASH_IN_TOTAL, readPacked(CASH_IN_TOTAL).add(amount));
        writeDisplayNumber(CASH_IN_COUNT, 3, displayNumber(CASH_IN_COUNT, 3) + 1);
      } else if (debitCredit == 'D') {
        writePacked(CASH_OUT_TOTAL, readPacked(CASH_OUT_TOTAL).add(amount));
        writeDisplayNumber(CASH_OUT_COUNT, 3, displayNumber(CASH_OUT_COUNT, 3) + 1);
      } else {
        writeDisplayNumber(RETURN_CODE, 2, 4);
      }
      countBranch(item + ITEM_BRANCH);
      countAccount(item + ITEM_ACCT);
    }
    if (branchCount > 1) writeChar(MULTI_BRANCH_FLAG, 'Y');
  }

  private void countBranch(int branchOffset) {
    for (int i = 0; i < branchCount; i++) {
      if (bytesEqual(branches[i], parms, branchOffset, 5)) return;
    }
    if (branchCount < branches.length) {
      copyBytes(parms, branchOffset, branches[branchCount], 0, 5);
    }
    branchCount++;
  }

  private void countAccount(int accountOffset) {
    int count = displayNumber(ACCOUNT_COUNT, 2);
    for (int i = 0; i < count; i++) {
      if (bytesEqual(accounts[i], parms, accountOffset, 12)) return;
    }
    count++;
    writeDisplayNumber(ACCOUNT_COUNT, 2, count);
    int storedCount = displayNumber(ACCOUNT_COUNT, 2);
    if (storedCount >= 1 && storedCount <= accounts.length) {
      copyBytes(parms, accountOffset, accounts[storedCount - 1], 0, 12);
    }
  }

  private void applyThreshold() {
    if (readPacked(CASH_IN_TOTAL).compareTo(CTR_THRESHOLD) > 0) {
      writeChar(CASH_IN_REPORTABLE, 'Y');
      if (displayNumber(CASH_IN_COUNT, 3) > 1) writeChar(AGGREGATED_FLAG, 'Y');
    }
    if (readPacked(CASH_OUT_TOTAL).compareTo(CTR_THRESHOLD) > 0) {
      writeChar(CASH_OUT_REPORTABLE, 'Y');
      if (displayNumber(CASH_OUT_COUNT, 3) > 1) writeChar(AGGREGATED_FLAG, 'Y');
    }

    boolean inReportable = byteAt(parms, CASH_IN_REPORTABLE) == 'Y';
    boolean outReportable = byteAt(parms, CASH_OUT_REPORTABLE) == 'Y';
    if (inReportable && outReportable) {
      writeChar(OVER_THRESHOLD, 'Y');
      writeChar(CTR_REQUIRED, 'Y');
      writeText(DECISION_TEXT, 60, "CASH IN AND CASH OUT EACH EXCEED $10,000");
    } else if (inReportable) {
      writeChar(OVER_THRESHOLD, 'Y');
      writeChar(CTR_REQUIRED, 'Y');
      writeText(DECISION_TEXT, 60, "CASH IN EXCEEDS $10,000");
    } else if (outReportable) {
      writeChar(OVER_THRESHOLD, 'Y');
      writeChar(CTR_REQUIRED, 'Y');
      writeText(DECISION_TEXT, 60, "CASH OUT EXCEEDS $10,000");
    } else {
      writeText(DECISION_TEXT, 60, "BELOW CTR THRESHOLD - NOT REPORTABLE");
    }
  }

  private void applyExemption() {
    boolean exempt = byteAt(parms, CTR_EXEMPT_FLAG) == 'Y';
    boolean msb = byteAt(parms, MSB_FLAG) == 'Y';
    boolean overThreshold = byteAt(parms, OVER_THRESHOLD) == 'Y';
    if (exempt && msb) {
      writeChar(EXEMPT_STATUS, 'I');
      if (overThreshold) {
        writeText(DECISION_TEXT, 60, "MSB INELIGIBLE FOR EXEMPTION - CTR FILED");
      }
      writeChar(EXEMPT_REVIEW_FLAG, 'Y');
      writeText(EXEMPT_REVIEW_NOTE, 60, "REVOKE EXEMPTION - MSB IS INELIGIBLE");
    } else if (exempt) {
      writeChar(EXEMPT_STATUS, 'E');
      if (overThreshold) {
        writeChar(CTR_REQUIRED, 'N');
        writeChar(EXEMPT_REVIEW_FLAG, 'Y');
        writeText(DECISION_TEXT, 60, "EXEMPT PERSON - NO CTR (31 CFR 1020.315)");
        writeText(EXEMPT_REVIEW_NOTE, 60, "ANNUAL EXEMPTION REVIEW REQUIRED");
      }
    } else {
      writeChar(EXEMPT_STATUS, 'N');
    }
  }

  private void setFilingDate(ProgramContext ctx) {
    if (byteAt(parms, CTR_REQUIRED) != 'Y') return;
    byte[] dateParms = initializedDateParms("ADDD");
    copyBytes(parms, BUSINESS_DATE, dateParms, 4, 8);
    writeDisplayNumber(dateParms, 20, 5, FILING_DAYS);
    callDateUtil(ctx, dateParms);
    copyBytes(dateParms, 25, parms, FILING_DUE_DATE, 8);
  }

  private byte[] initializedDateParms(String function) {
    byte[] dateParms = new byte[43];
    CobolRuntime.fill(dateParms, 0, 43, (byte) ' ');
    writeDisplayNumber(dateParms, 4, 8, 0);
    writeDisplayNumber(dateParms, 12, 8, 0);
    writeDisplayNumber(dateParms, 20, 5, 0);
    writeDisplayNumber(dateParms, 25, 8, 0);
    writeDisplayNumber(dateParms, 33, 7, 0);
    writeDisplayNumber(dateParms, 41, 2, 0);
    writeText(dateParms, 0, 4, function);
    return dateParms;
  }

  private void callDateUtil(ProgramContext ctx, byte[] dateParms) {
    // The host callee mutates this parameter block in place, exactly as in COBOL.
    ctx.env.call("DATEUTIL", dateParms);
  }

  private int displayNumber(int offset, int digits) {
    return CobolRuntime.readDisplayDecimal(parms, offset, digits, 0, false, false, false).intValue();
  }

  private void writeDisplayNumber(int offset, int digits, int value) {
    writeDisplayNumber(parms, offset, digits, value);
  }

  private static void writeDisplayNumber(byte[] memory, int offset, int digits, int value) {
    CobolRuntime.writeDisplayDecimal(memory, offset, digits, 0, false, false, false,
        BigDecimal.valueOf(value), false);
  }

  private BigDecimal readPacked(int offset) {
    return CobolRuntime.readComp3(parms, offset, 8, 15, 2, true);
  }

  private void writePacked(int offset, BigDecimal value) {
    CobolRuntime.writeComp3(parms, offset, 8, 15, 2, true, value, false);
  }

  private void writeChar(int offset, char value) {
    if (offset >= 0 && offset < parms.length) parms[offset] = (byte) value;
  }

  private void writeText(int offset, int length, String value) {
    writeText(parms, offset, length, value);
  }

  private static void writeText(byte[] memory, int offset, int length, String value) {
    CobolRuntime.writeAlpha(memory, offset, length, value);
  }

  private static int byteAt(byte[] memory, int offset) {
    return CobolRuntime.byteAt(memory, offset) & 0xff;
  }

  private static void copyBytes(byte[] source, int sourceOffset, byte[] target, int targetOffset, int length) {
    for (int i = 0; i < length; i++) {
      target[targetOffset + i] = CobolRuntime.byteAt(source, sourceOffset + i);
    }
  }

  private static boolean bytesEqual(byte[] left, byte[] right, int rightOffset, int length) {
    for (int i = 0; i < length; i++) {
      if (CobolRuntime.byteAt(left, i) != CobolRuntime.byteAt(right, rightOffset + i)) return false;
    }
    return true;
  }
}
