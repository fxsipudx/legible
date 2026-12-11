import java.math.BigDecimal;

/**
 * Currency Transaction Report determination rules, translated from CTRRULE.
 */
public class CandidateProgram implements ProgramContract {
  private static final int PARMS_LENGTH = 2786;

  private static final int BUSINESS_DATE = 0;
  private static final int CTR_EXEMPT_FLAG = 19;
  private static final int MSB_FLAG = 20;
  private static final int ITEM_COUNT = 21;
  private static final int ITEMS = 24;
  private static final int ITEM_STRIDE = 26;
  private static final int ITEM_DRCR = 12;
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
  private static final int CTR_FILING_DAYS = 15;

  @Override
  public void execute(ProgramContext ctx) {
    byte[] parms = ctx.arg(0, "CTR-RULE-PARMS", PARMS_LENGTH);

    initialise(parms, ctx);
    if (unsignedDisplay(parms, RETURN_CODE, 2) == 0) {
      aggregateCash(parms);
      applyThreshold(parms);
      applyExemption(parms);
      setFilingDate(parms, ctx);
    }
  }

  private void initialise(byte[] parms, ProgramContext ctx) {
    writeUnsignedDisplay(parms, RETURN_CODE, 2, 0);
    writePacked(parms, CASH_IN_TOTAL, BigDecimal.ZERO);
    writePacked(parms, CASH_OUT_TOTAL, BigDecimal.ZERO);
    writeUnsignedDisplay(parms, CASH_IN_COUNT, 3, 0);
    writeUnsignedDisplay(parms, CASH_OUT_COUNT, 3, 0);
    writeUnsignedDisplay(parms, FILING_DUE_DATE, 8, 0);
    writeUnsignedDisplay(parms, ACCOUNT_COUNT, 2, 0);

    writeAlpha(parms, CTR_REQUIRED, 1, "N");
    writeAlpha(parms, CASH_IN_REPORTABLE, 1, "N");
    writeAlpha(parms, CASH_OUT_REPORTABLE, 1, "N");
    writeAlpha(parms, OVER_THRESHOLD, 1, "N");
    writeAlpha(parms, AGGREGATED_FLAG, 1, "N");
    writeAlpha(parms, MULTI_BRANCH_FLAG, 1, "N");
    writeAlpha(parms, EXEMPT_REVIEW_FLAG, 1, "N");
    writeAlpha(parms, EXEMPT_STATUS, 1, "N");
    writeAlpha(parms, EXEMPT_REVIEW_NOTE, 60, "");
    writeAlpha(parms, DECISION_TEXT, 60, "");

    int itemCount = unsignedDisplay(parms, ITEM_COUNT, 3);
    if (itemCount == 0 || itemCount > 100) {
      writeUnsignedDisplay(parms, RETURN_CODE, 2, 12);
      writeAlpha(parms, DECISION_TEXT, 60, "INVALID ITEM COUNT");
      return;
    }

    byte[] dateParms = initializedDateParms();
    writeAlpha(dateParms, 0, 4, "VALD");
    moveDisplay(parms, BUSINESS_DATE, dateParms, 4, 8, false);
    ctx.env.call("DATEUTIL", dateParms);

    if (CobolRuntime.byteAt(dateParms, 40) != 'Y') {
      writeUnsignedDisplay(parms, RETURN_CODE, 2, 12);
      writeAlpha(parms, DECISION_TEXT, 60, "INVALID BUSINESS DATE");
    }
  }

  private void aggregateCash(byte[] parms) {
    int itemCount = unsignedDisplay(parms, ITEM_COUNT, 3);
    String[] branches = new String[100];
    String[] accounts = new String[100];
    int branchCount = 0;
    int accountCount = 0;

    for (int itemNumber = 1; itemNumber <= itemCount; itemNumber++) {
      int item = ITEMS + (itemNumber - 1) * ITEM_STRIDE;
      int debitCredit = CobolRuntime.byteAt(parms, item + ITEM_DRCR) & 0xff;
      BigDecimal amount = readPacked(parms, item + ITEM_AMOUNT);

      if (debitCredit == 'C') {
        BigDecimal total = readPacked(parms, CASH_IN_TOTAL).add(amount);
        writePacked(parms, CASH_IN_TOTAL, total);
        incrementUnsignedDisplay(parms, CASH_IN_COUNT, 3);
      } else if (debitCredit == 'D') {
        BigDecimal total = readPacked(parms, CASH_OUT_TOTAL).add(amount);
        writePacked(parms, CASH_OUT_TOTAL, total);
        incrementUnsignedDisplay(parms, CASH_OUT_COUNT, 3);
      } else {
        writeUnsignedDisplay(parms, RETURN_CODE, 2, 4);
      }

      String branch = CobolRuntime.readAlpha(parms, item + ITEM_BRANCH, 5);
      if (!contains(branches, branchCount, branch)) {
        branchCount++;
        if (branchCount <= branches.length) {
          branches[branchCount - 1] = branch;
        }
      }

      String account = CobolRuntime.readAlpha(parms, item, 12);
      if (!contains(accounts, accountCount, account)) {
        accountCount = (accountCount + 1) % 100;
        if (accountCount != 0) {
          accounts[accountCount - 1] = account;
        }
        writeUnsignedDisplay(parms, ACCOUNT_COUNT, 2, accountCount);
      }
    }

    if (branchCount > 1) {
      writeAlpha(parms, MULTI_BRANCH_FLAG, 1, "Y");
    }
  }

  private void applyThreshold(byte[] parms) {
    boolean cashInReportable = readPacked(parms, CASH_IN_TOTAL).compareTo(CTR_THRESHOLD) > 0;
    boolean cashOutReportable = readPacked(parms, CASH_OUT_TOTAL).compareTo(CTR_THRESHOLD) > 0;

    if (cashInReportable) {
      writeAlpha(parms, CASH_IN_REPORTABLE, 1, "Y");
      if (unsignedDisplay(parms, CASH_IN_COUNT, 3) > 1) {
        writeAlpha(parms, AGGREGATED_FLAG, 1, "Y");
      }
    }
    if (cashOutReportable) {
      writeAlpha(parms, CASH_OUT_REPORTABLE, 1, "Y");
      if (unsignedDisplay(parms, CASH_OUT_COUNT, 3) > 1) {
        writeAlpha(parms, AGGREGATED_FLAG, 1, "Y");
      }
    }

    if (cashInReportable && cashOutReportable) {
      writeAlpha(parms, OVER_THRESHOLD, 1, "Y");
      writeAlpha(parms, CTR_REQUIRED, 1, "Y");
      writeAlpha(parms, DECISION_TEXT, 60, "CASH IN AND CASH OUT EACH EXCEED $10,000");
    } else if (cashInReportable) {
      writeAlpha(parms, OVER_THRESHOLD, 1, "Y");
      writeAlpha(parms, CTR_REQUIRED, 1, "Y");
      writeAlpha(parms, DECISION_TEXT, 60, "CASH IN EXCEEDS $10,000");
    } else if (cashOutReportable) {
      writeAlpha(parms, OVER_THRESHOLD, 1, "Y");
      writeAlpha(parms, CTR_REQUIRED, 1, "Y");
      writeAlpha(parms, DECISION_TEXT, 60, "CASH OUT EXCEEDS $10,000");
    } else {
      writeAlpha(parms, DECISION_TEXT, 60, "BELOW CTR THRESHOLD - NOT REPORTABLE");
    }
  }

  private void applyExemption(byte[] parms) {
    boolean exemptFlag = CobolRuntime.byteAt(parms, CTR_EXEMPT_FLAG) == 'Y';
    boolean msbFlag = CobolRuntime.byteAt(parms, MSB_FLAG) == 'Y';
    boolean overThreshold = CobolRuntime.byteAt(parms, OVER_THRESHOLD) == 'Y';

    if (exemptFlag && msbFlag) {
      writeAlpha(parms, EXEMPT_STATUS, 1, "I");
      if (overThreshold) {
        writeAlpha(parms, DECISION_TEXT, 60, "MSB INELIGIBLE FOR EXEMPTION - CTR FILED");
      }
      writeAlpha(parms, EXEMPT_REVIEW_FLAG, 1, "Y");
      writeAlpha(parms, EXEMPT_REVIEW_NOTE, 60, "REVOKE EXEMPTION - MSB IS INELIGIBLE");
    } else if (exemptFlag) {
      writeAlpha(parms, EXEMPT_STATUS, 1, "E");
      if (overThreshold) {
        writeAlpha(parms, CTR_REQUIRED, 1, "N");
        writeAlpha(parms, EXEMPT_REVIEW_FLAG, 1, "Y");
        writeAlpha(parms, DECISION_TEXT, 60, "EXEMPT PERSON - NO CTR (31 CFR 1020.315)");
        writeAlpha(parms, EXEMPT_REVIEW_NOTE, 60, "ANNUAL EXEMPTION REVIEW REQUIRED");
      }
    } else {
      writeAlpha(parms, EXEMPT_STATUS, 1, "N");
    }
  }

  private void setFilingDate(byte[] parms, ProgramContext ctx) {
    if (CobolRuntime.byteAt(parms, CTR_REQUIRED) != 'Y') {
      return;
    }

    byte[] dateParms = initializedDateParms();
    writeAlpha(dateParms, 0, 4, "ADDD");
    moveDisplay(parms, BUSINESS_DATE, dateParms, 4, 8, false);
    CobolRuntime.writeDisplayDecimal(dateParms, 20, 5, 0, true, false, false,
        BigDecimal.valueOf(CTR_FILING_DAYS), false);
    ctx.env.call("DATEUTIL", dateParms);
    moveDisplay(dateParms, 25, parms, FILING_DUE_DATE, 8, false);
  }

  private static byte[] initializedDateParms() {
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

  private static boolean contains(String[] values, int count, String wanted) {
    for (int i = 0; i < count && i < values.length; i++) {
      if (wanted.equals(values[i])) {
        return true;
      }
    }
    return false;
  }

  private static BigDecimal readPacked(byte[] memory, int offset) {
    return CobolRuntime.readComp3(memory, offset, 8, 15, 2, true);
  }

  private static void writePacked(byte[] memory, int offset, BigDecimal value) {
    CobolRuntime.writeComp3(memory, offset, 8, 15, 2, true, value, false);
  }

  private static int unsignedDisplay(byte[] memory, int offset, int digits) {
    return CobolRuntime.readDisplayDecimal(memory, offset, digits, 0, false, false, false).intValue();
  }

  private static void writeUnsignedDisplay(byte[] memory, int offset, int digits, int value) {
    CobolRuntime.writeDisplayDecimal(memory, offset, digits, 0, false, false, false,
        BigDecimal.valueOf(value), false);
  }

  private static void incrementUnsignedDisplay(byte[] memory, int offset, int digits) {
    writeUnsignedDisplay(memory, offset, digits, unsignedDisplay(memory, offset, digits) + 1);
  }

  private static void moveDisplay(byte[] source, int sourceOffset, byte[] target, int targetOffset,
      int digits, boolean signed) {
    BigDecimal value = CobolRuntime.readDisplayDecimal(source, sourceOffset, digits, 0, signed, false, false);
    CobolRuntime.writeDisplayDecimal(target, targetOffset, digits, 0, signed, false, false, value, false);
  }

  private static void writeAlpha(byte[] memory, int offset, int length, String value) {
    CobolRuntime.writeAlpha(memory, offset, length, value == null ? "" : value);
  }
}
