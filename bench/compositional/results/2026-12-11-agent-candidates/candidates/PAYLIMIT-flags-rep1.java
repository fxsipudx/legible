import java.math.BigDecimal;
import java.util.Arrays;
import java.util.HashSet;
import java.util.Set;

public class CandidateProgram implements ProgramContract {
  private static final int PARM_LENGTH = 161;

  private static final int PAY_TYPE = 0;
  private static final int AMOUNT = 1;
  private static final int SEGMENT = 9;
  private static final int ACCT_OPEN_DATE = 11;
  private static final int BUSINESS_DATE = 19;
  private static final int ACH_USED_TODAY = 27;
  private static final int WIRE_USED_TODAY = 35;
  private static final int BOOK_USED_TODAY = 43;
  private static final int ACCT_ACH_LIMIT = 51;
  private static final int ACCT_WIRE_LIMIT = 59;
  private static final int BENE_COUNTRY = 67;
  private static final int DECISION = 69;
  private static final int REASON_CODE = 70;
  private static final int REASON_TEXT = 74;
  private static final int DUAL_APPROVAL_FLAG = 124;
  private static final int COMPLIANCE_FLAG = 125;
  private static final int NEW_ACCT_FLAG = 126;
  private static final int TXN_LIMIT = 127;
  private static final int DAILY_LIMIT = 135;
  private static final int DAILY_REMAINING = 143;
  private static final int DUAL_THRESHOLD = 151;
  private static final int RETURN_CODE = 159;

  private static final BigDecimal ZERO = BigDecimal.ZERO;
  private static final BigDecimal NEW_ACCOUNT_ACH_LIMIT = new BigDecimal("2500.00");
  private static final BigDecimal RETAIL_DUAL_THRESHOLD = new BigDecimal("50000.00");
  private static final BigDecimal CORPORATE_DUAL_THRESHOLD = new BigDecimal("1000000.00");
  private static final BigDecimal DEFAULT_CORPORATE_ACH_LIMIT = new BigDecimal("50000000.00");
  private static final BigDecimal DEFAULT_CORPORATE_WIRE_LIMIT = new BigDecimal("250000000.00");
  private static final BigDecimal UNLIMITED = new BigDecimal("9999999999999.99");
  private static final BigDecimal NEW_ACCOUNT_DAYS = new BigDecimal("30");

  private static final LimitRule[] LIMIT_RULES = {
      new LimitRule('A', 'A', "10000.00", "25000.00"),
      new LimitRule('S', 'A', "10000.00", "25000.00"),
      new LimitRule('W', 'W', "100000.00", "100000.00"),
      new LimitRule('I', 'W', "100000.00", "100000.00"),
      new LimitRule('B', 'B', "250000.00", "250000.00")
  };

  private static final SegmentRule[] SEGMENT_RULES = {
      new SegmentRule("RT", 1, 'M'),
      new SegmentRule("MA", 2, 'M'),
      new SegmentRule("PW", 10, 'M'),
      new SegmentRule("CB", 0, 'A'),
      new SegmentRule("IN", 0, 'A')
  };

  private static final Set<String> HIGH_RISK_COUNTRIES = new HashSet<>(Arrays.asList(
      "AF", "BY", "MM", "VE", "YE", "HT", "SS", "NI", "PH", "CU", "IR", "KP", "SY"));

  @Override
  public void execute(ProgramContext ctx) {
    byte[] parms = ctx.arg(0, "PAY-LIMIT-PARMS", PARM_LENGTH);
    new PaymentLimitEvaluation(parms).run(ctx);
    ctx.returnCode = 0;
  }

  private static final class LimitRule {
    final char paymentType;
    final char group;
    final BigDecimal perTransaction;
    final BigDecimal daily;

    LimitRule(char paymentType, char group, String perTransaction, String daily) {
      this.paymentType = paymentType;
      this.group = group;
      this.perTransaction = new BigDecimal(perTransaction);
      this.daily = new BigDecimal(daily);
    }
  }

  private static final class SegmentRule {
    final String code;
    final int multiplier;
    final char method;

    SegmentRule(String code, int multiplier, char method) {
      this.code = code;
      this.multiplier = multiplier;
      this.method = method;
    }
  }

  private static final class PaymentLimitEvaluation {
    private final byte[] parms;
    private final BigDecimal amount;
    private final char paymentType;
    private final String segment;
    private final String beneficiaryCountry;

    private LimitRule limitRule;
    private char limitGroup;
    private boolean corporate;
    private BigDecimal usedToday = ZERO;
    private BigDecimal projected = ZERO;

    PaymentLimitEvaluation(byte[] parms) {
      this.parms = parms;
      this.paymentType = alphaByte(parms, PAY_TYPE);
      this.amount = readPacked(parms, AMOUNT);
      this.segment = CobolRuntime.readAlpha(parms, SEGMENT, 2);
      this.beneficiaryCountry = CobolRuntime.readAlpha(parms, BENE_COUNTRY, 2);
    }

    void run(ProgramContext ctx) {
      initialise();
      if (unsignedDisplayAt(RETURN_CODE, 2).signum() != 0) {
        return;
      }
      setLimits(ctx);
      evaluateDeclines();
      if (!isDecision('D')) {
        evaluateApprovals();
      }
      finishDecision();
    }

    private void initialise() {
      writePacked(TXN_LIMIT, ZERO);
      writePacked(DAILY_LIMIT, ZERO);
      writePacked(DAILY_REMAINING, ZERO);
      writePacked(DUAL_THRESHOLD, ZERO);
      writeUnsignedDisplay(RETURN_CODE, 2, ZERO);
      writeAlpha(DECISION, 1, " ");
      writeAlpha(REASON_CODE, 4, "");
      writeAlpha(REASON_TEXT, 50, "");
      writeAlpha(DUAL_APPROVAL_FLAG, 1, "N");
      writeAlpha(COMPLIANCE_FLAG, 1, "N");
      writeAlpha(NEW_ACCT_FLAG, 1, "N");

      if (amount.signum() <= 0) {
        decline("AMTZ", "AMOUNT MUST BE GREATER THAN ZERO");
        writeUnsignedDisplay(RETURN_CODE, 2, new BigDecimal("8"));
        return;
      }

      for (LimitRule rule : LIMIT_RULES) {
        if (rule.paymentType == paymentType) {
          limitRule = rule;
          limitGroup = rule.group;
          return;
        }
      }
      decline("TYPE", "INVALID PAYMENT TYPE");
      writeUnsignedDisplay(RETURN_CODE, 2, new BigDecimal("12"));
    }

    private void setLimits(ProgramContext ctx) {
      int multiplier = 1;
      char method = 'M';
      for (SegmentRule rule : SEGMENT_RULES) {
        if (rule.code.equals(segment)) {
          multiplier = rule.multiplier;
          method = rule.method;
          break;
        }
      }

      if (limitGroup == 'A') {
        usedToday = readPacked(parms, ACH_USED_TODAY);
      } else if (limitGroup == 'W') {
        usedToday = readPacked(parms, WIRE_USED_TODAY);
      } else {
        usedToday = readPacked(parms, BOOK_USED_TODAY);
      }

      corporate = method == 'A';
      if (corporate) {
        writePacked(DUAL_THRESHOLD, CORPORATE_DUAL_THRESHOLD);
        BigDecimal dailyLimit;
        if (limitGroup == 'A') {
          BigDecimal accountLimit = readPacked(parms, ACCT_ACH_LIMIT);
          dailyLimit = accountLimit.signum() > 0 ? accountLimit : DEFAULT_CORPORATE_ACH_LIMIT;
        } else if (limitGroup == 'W') {
          BigDecimal accountLimit = readPacked(parms, ACCT_WIRE_LIMIT);
          dailyLimit = accountLimit.signum() > 0 ? accountLimit : DEFAULT_CORPORATE_WIRE_LIMIT;
        } else {
          dailyLimit = UNLIMITED;
        }
        writePacked(DAILY_LIMIT, dailyLimit);
        writePacked(TXN_LIMIT, readPacked(parms, DAILY_LIMIT));
      } else {
        writePacked(DUAL_THRESHOLD, RETAIL_DUAL_THRESHOLD);
        writePacked(TXN_LIMIT, limitRule.perTransaction.multiply(BigDecimal.valueOf(multiplier)));
        writePacked(DAILY_LIMIT, limitRule.daily.multiply(BigDecimal.valueOf(multiplier)));
      }

      determineAccountAge(ctx);
      if (isNewAccount() && limitGroup == 'A') {
        writePacked(DAILY_LIMIT, NEW_ACCOUNT_ACH_LIMIT);
        if (readPacked(parms, TXN_LIMIT).compareTo(NEW_ACCOUNT_ACH_LIMIT) > 0) {
          writePacked(TXN_LIMIT, NEW_ACCOUNT_ACH_LIMIT);
        }
      }

      projected = packedFieldValue(usedToday.add(amount));
      writePacked(DAILY_REMAINING, readPacked(parms, DAILY_LIMIT).subtract(usedToday));
      if (readPacked(parms, DAILY_REMAINING).signum() < 0) {
        writePacked(DAILY_REMAINING, ZERO);
      }
    }

    private void determineAccountAge(ProgramContext ctx) {
      BigDecimal openDate = unsignedDisplayAt(ACCT_OPEN_DATE, 8);
      if (openDate.signum() <= 0) {
        return;
      }

      byte[] dateParms = new byte[43];
      initialiseDateParms(dateParms);
      CobolRuntime.writeAlpha(dateParms, 0, 4, "DIFF");
      CobolRuntime.copyBytesPadded(parms, ACCT_OPEN_DATE, dateParms, 4, 8);
      CobolRuntime.copyBytesPadded(parms, BUSINESS_DATE, dateParms, 12, 8);
      ctx.env.call("DATEUTIL", dateParms);

      BigDecimal ageDays = CobolRuntime.readDisplayDecimal(dateParms, 33, 7, 0, true, false, false);
      BigDecimal dateReturnCode = CobolRuntime.readDisplayDecimal(dateParms, 41, 2, 0, false, false, false);
      if (dateReturnCode.signum() == 0 && ageDays.compareTo(NEW_ACCOUNT_DAYS) < 0) {
        writeAlpha(NEW_ACCT_FLAG, 1, "Y");
      }
    }

    private void evaluateDeclines() {
      BigDecimal transactionLimit = readPacked(parms, TXN_LIMIT);
      BigDecimal dailyLimit = readPacked(parms, DAILY_LIMIT);

      if (isNewAccount() && limitGroup == 'A'
          && projected.compareTo(NEW_ACCOUNT_ACH_LIMIT) > 0) {
        decline("LNEW", "NEW ACCOUNT ACH LIMIT 2,500 PER DAY EXCEEDED");
      } else if (amount.compareTo(transactionLimit) > 0 && corporate) {
        needsApproval("LOVR", "ACCOUNT LIMIT EXCEEDED - TREASURY OVERRIDE");
        writeAlpha(DUAL_APPROVAL_FLAG, 1, "Y");
      } else if (amount.compareTo(transactionLimit) > 0) {
        decline("LTXN", "PER-TRANSACTION LIMIT EXCEEDED");
      } else if (projected.compareTo(dailyLimit) > 0 && corporate) {
        needsApproval("LOVR", "DAILY ACCOUNT LIMIT EXCEEDED - OVERRIDE");
        writeAlpha(DUAL_APPROVAL_FLAG, 1, "Y");
      } else if (projected.compareTo(dailyLimit) > 0) {
        decline("LDAY", "DAILY AGGREGATE LIMIT EXCEEDED");
      }
    }

    private void evaluateApprovals() {
      boolean highRisk = paymentType == 'I' && HIGH_RISK_COUNTRIES.contains(beneficiaryCountry);
      if (highRisk) {
        writeAlpha(DUAL_APPROVAL_FLAG, 1, "Y");
        writeAlpha(COMPLIANCE_FLAG, 1, "Y");
        if (!isDecision('N')) {
          needsApproval("HRCY", "HIGH-RISK COUNTRY - DUAL APPROVAL + COMPLIANCE");
        }
      }

      if (isAnyWire() && amount.compareTo(readPacked(parms, DUAL_THRESHOLD)) >= 0) {
        writeAlpha(DUAL_APPROVAL_FLAG, 1, "Y");
        if (!isDecision('N')) {
          needsApproval("DUAL", "WIRE AT OR ABOVE DUAL APPROVAL THRESHOLD");
        }
      }

      if (isAnyWire() && isNewAccount()) {
        writeAlpha(DUAL_APPROVAL_FLAG, 1, "Y");
        if (!isDecision('N')) {
          needsApproval("NEWW", "WIRE FROM ACCOUNT OPEN < 30 DAYS");
        }
      }
    }

    private void finishDecision() {
      if (isDecision('D')) {
        writeUnsignedDisplay(RETURN_CODE, 2, new BigDecimal("8"));
      } else if (isDecision('N')) {
        writeUnsignedDisplay(RETURN_CODE, 2, new BigDecimal("4"));
      } else {
        writeAlpha(DECISION, 1, "A");
        writeAlpha(REASON_CODE, 4, "OKAY");
        writeAlpha(REASON_TEXT, 50, "WITHIN LIMITS");
        writeUnsignedDisplay(RETURN_CODE, 2, ZERO);
      }
    }

    private boolean isAnyWire() {
      return paymentType == 'W' || paymentType == 'I';
    }

    private boolean isNewAccount() {
      return alphaByte(parms, NEW_ACCT_FLAG) == 'Y';
    }

    private boolean isDecision(char value) {
      return alphaByte(parms, DECISION) == value;
    }

    private void decline(String code, String text) {
      writeAlpha(DECISION, 1, "D");
      writeAlpha(REASON_CODE, 4, code);
      writeAlpha(REASON_TEXT, 50, text);
    }

    private void needsApproval(String code, String text) {
      writeAlpha(DECISION, 1, "N");
      writeAlpha(REASON_CODE, 4, code);
      writeAlpha(REASON_TEXT, 50, text);
    }

    private BigDecimal unsignedDisplayAt(int offset, int digits) {
      return CobolRuntime.readDisplayDecimal(parms, offset, digits, 0, false, false, false);
    }

    private void writeUnsignedDisplay(int offset, int digits, BigDecimal value) {
      CobolRuntime.writeDisplayDecimal(parms, offset, digits, 0, false, false, false, value, false);
    }

    private void writePacked(int offset, BigDecimal value) {
      CobolRuntime.writeComp3(parms, offset, 8, 15, 2, true, value, false);
    }

    private static BigDecimal readPacked(byte[] memory, int offset) {
      return CobolRuntime.readComp3(memory, offset, 8, 15, 2, true);
    }

    private static BigDecimal packedFieldValue(BigDecimal value) {
      byte[] packed = new byte[8];
      CobolRuntime.writeComp3(packed, 0, 8, 15, 2, true, value, false);
      return readPacked(packed, 0);
    }

    private static void initialiseDateParms(byte[] dateParms) {
      CobolRuntime.writeAlpha(dateParms, 0, 4, "");
      CobolRuntime.writeDisplayDecimal(dateParms, 4, 8, 0, false, false, false, ZERO, false);
      CobolRuntime.writeDisplayDecimal(dateParms, 12, 8, 0, false, false, false, ZERO, false);
      CobolRuntime.writeDisplayDecimal(dateParms, 20, 5, 0, true, false, false, ZERO, false);
      CobolRuntime.writeDisplayDecimal(dateParms, 25, 8, 0, false, false, false, ZERO, false);
      CobolRuntime.writeDisplayDecimal(dateParms, 33, 7, 0, true, false, false, ZERO, false);
      CobolRuntime.writeAlpha(dateParms, 40, 1, "");
      CobolRuntime.writeDisplayDecimal(dateParms, 41, 2, 0, false, false, false, ZERO, false);
    }

    private void writeAlpha(int offset, int length, String value) {
      CobolRuntime.writeAlpha(parms, offset, length, value);
    }

    private static char alphaByte(byte[] memory, int offset) {
      return (char) (CobolRuntime.byteAt(memory, offset) & 0xff);
    }
  }
}
