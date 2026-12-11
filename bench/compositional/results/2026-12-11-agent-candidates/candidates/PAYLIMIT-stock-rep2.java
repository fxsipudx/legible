import java.math.BigDecimal;
import java.math.BigInteger;
import java.math.RoundingMode;
import java.util.Arrays;

/**
 * Payment limit rules implemented against the byte layout of PAY-LIMIT-PARMS.
 * Monetary values use the same scale and truncation as the COBOL COMP-3 fields.
 */
public class CandidateProgram implements ProgramContract {
  private static final BigDecimal ZERO = BigDecimal.ZERO;
  private static final BigDecimal NEW_ACCOUNT_ACH_LIMIT = money("2500.00");
  private static final BigDecimal DUAL_THRESHOLD_RETAIL = money("50000.00");
  private static final BigDecimal DUAL_THRESHOLD_CORPORATE = money("1000000.00");
  private static final BigDecimal CORPORATE_DEFAULT_ACH_LIMIT = money("50000000.00");
  private static final BigDecimal CORPORATE_DEFAULT_WIRE_LIMIT = money("250000000.00");
  private static final BigDecimal UNLIMITED = money("9999999999999.99");
  private static final int NEW_ACCOUNT_DAYS = 30;

  private static final LimitRule[] LIMIT_RULES = {
      new LimitRule('A', 'A', money("10000.00"), money("25000.00")),
      new LimitRule('S', 'A', money("10000.00"), money("25000.00")),
      new LimitRule('W', 'W', money("100000.00"), money("100000.00")),
      new LimitRule('I', 'W', money("100000.00"), money("100000.00")),
      new LimitRule('B', 'B', money("250000.00"), money("250000.00"))
  };

  private static final SegmentRule[] SEGMENT_RULES = {
      new SegmentRule("RT", 1, 'M'),
      new SegmentRule("MA", 2, 'M'),
      new SegmentRule("PW", 10, 'M'),
      new SegmentRule("CB", 0, 'A'),
      new SegmentRule("IN", 0, 'A')
  };

  private static final String[] HIGH_RISK_COUNTRIES = {
      "AF", "BY", "MM", "VE", "YE", "HT", "SS", "NI", "PH", "CU", "IR", "KP", "SY"
  };

  @Override
  public void execute(ProgramContext ctx) {
    byte[] parms = ctx.arg(0, "PAY-LIMIT-PARMS", 161);
    ctx.returnCode = 0;

    PaymentLimits limits = new PaymentLimits();
    boolean inputAccepted = initialise(parms, limits);
    if (!inputAccepted) {
      return;
    }
    setLimits(parms, limits, ctx);
    evaluateDeclines(parms, limits);
    if (decision(parms) != 'D') {
      evaluateApprovals(parms, limits);
    }
    completeDecision(parms);
  }

  private static boolean initialise(byte[] parms, PaymentLimits limits) {
    writeMoney(parms, 127, ZERO);
    writeMoney(parms, 135, ZERO);
    writeMoney(parms, 143, ZERO);
    writeMoney(parms, 151, ZERO);
    writeText(parms, 69, 1, " ");
    writeText(parms, 70, 4, "");
    writeText(parms, 74, 50, "");
    writeText(parms, 124, 1, "N");
    writeText(parms, 125, 1, "N");
    writeText(parms, 126, 1, "N");
    writeUnsignedNumber(parms, 159, 2, 0);

    if (amount(parms).compareTo(ZERO) <= 0) {
      decline(parms, "AMTZ", "AMOUNT MUST BE GREATER THAN ZERO", 8);
      return false;
    }

    for (LimitRule rule : LIMIT_RULES) {
      if (rule.type == paymentType(parms)) {
        limits.group = rule.group;
        limits.rule = rule;
        return true;
      }
    }
    decline(parms, "TYPE", "INVALID PAYMENT TYPE", 12);
    return false;
  }

  private static void setLimits(byte[] parms, PaymentLimits limits, ProgramContext ctx) {
    int multiplier = 1;
    char method = 'M';
    String segment = alpha(parms, 9, 2);
    for (SegmentRule rule : SEGMENT_RULES) {
      if (rule.code.equals(segment)) {
        multiplier = rule.multiplier;
        method = rule.method;
        break;
      }
    }

    BigDecimal usedToday;
    if (limits.group == 'A') {
      usedToday = moneyAt(parms, 27);
    } else if (limits.group == 'W') {
      usedToday = moneyAt(parms, 35);
    } else {
      usedToday = moneyAt(parms, 43);
    }

    boolean corporate = method == 'A';
    if (corporate) {
      writeMoney(parms, 151, DUAL_THRESHOLD_CORPORATE);
      BigDecimal dailyLimit;
      if (limits.group == 'A') {
        BigDecimal accountLimit = moneyAt(parms, 51);
        dailyLimit = accountLimit.compareTo(ZERO) > 0 ? accountLimit : CORPORATE_DEFAULT_ACH_LIMIT;
      } else if (limits.group == 'W') {
        BigDecimal accountLimit = moneyAt(parms, 59);
        dailyLimit = accountLimit.compareTo(ZERO) > 0 ? accountLimit : CORPORATE_DEFAULT_WIRE_LIMIT;
      } else {
        dailyLimit = UNLIMITED;
      }
      writeMoney(parms, 135, dailyLimit);
      writeMoney(parms, 127, dailyLimit);
    } else {
      writeMoney(parms, 151, DUAL_THRESHOLD_RETAIL);
      writeMoney(parms, 127, truncateMoney(limits.rule.perTransaction.multiply(BigDecimal.valueOf(multiplier))));
      writeMoney(parms, 135, truncateMoney(limits.rule.daily.multiply(BigDecimal.valueOf(multiplier))));
    }

    if (displayNumber(parms, 11, 8, false).compareTo(ZERO) > 0) {
      byte[] dateParms = initializedDateParms(parms);
      ctx.env.call("DATEUTIL", dateParms);
      int accountAgeDays = displayNumber(dateParms, 33, 7, true).intValue();
      if (displayNumber(dateParms, 41, 2, false).compareTo(ZERO) == 0 && accountAgeDays < NEW_ACCOUNT_DAYS) {
        writeText(parms, 126, 1, "Y");
      }
    }

    boolean newAccount = charAt(parms, 126) == 'Y';
    if (newAccount && limits.group == 'A') {
      writeMoney(parms, 135, NEW_ACCOUNT_ACH_LIMIT);
      if (moneyAt(parms, 127).compareTo(NEW_ACCOUNT_ACH_LIMIT) > 0) {
        writeMoney(parms, 127, NEW_ACCOUNT_ACH_LIMIT);
      }
    }

    limits.projected = truncateMoney(usedToday.add(amount(parms)));
    BigDecimal remaining = truncateMoney(moneyAt(parms, 135).subtract(usedToday));
    if (remaining.compareTo(ZERO) < 0) {
      remaining = ZERO;
    }
    writeMoney(parms, 143, remaining);
    limits.corporate = corporate;
  }

  private static void evaluateDeclines(byte[] parms, PaymentLimits limits) {
    BigDecimal amount = amount(parms);
    BigDecimal transactionLimit = moneyAt(parms, 127);
    BigDecimal dailyLimit = moneyAt(parms, 135);
    boolean newAccountAch = charAt(parms, 126) == 'Y' && limits.group == 'A';

    if (newAccountAch && limits.projected.compareTo(NEW_ACCOUNT_ACH_LIMIT) > 0) {
      decline(parms, "LNEW", "NEW ACCOUNT ACH LIMIT 2,500 PER DAY EXCEEDED", 0);
    } else if (amount.compareTo(transactionLimit) > 0 && limits.corporate) {
      needsApproval(parms, "LOVR", "ACCOUNT LIMIT EXCEEDED - TREASURY OVERRIDE");
      writeText(parms, 124, 1, "Y");
    } else if (amount.compareTo(transactionLimit) > 0) {
      decline(parms, "LTXN", "PER-TRANSACTION LIMIT EXCEEDED", 0);
    } else if (limits.projected.compareTo(dailyLimit) > 0 && limits.corporate) {
      needsApproval(parms, "LOVR", "DAILY ACCOUNT LIMIT EXCEEDED - OVERRIDE");
      writeText(parms, 124, 1, "Y");
    } else if (limits.projected.compareTo(dailyLimit) > 0) {
      decline(parms, "LDAY", "DAILY AGGREGATE LIMIT EXCEEDED", 0);
    }
  }

  private static void evaluateApprovals(byte[] parms, PaymentLimits limits) {
    boolean highRisk = false;
    if (paymentType(parms) == 'I') {
      String country = alpha(parms, 67, 2);
      for (String highRiskCountry : HIGH_RISK_COUNTRIES) {
        if (highRiskCountry.equals(country)) {
          highRisk = true;
          break;
        }
      }
    }

    if (highRisk) {
      writeText(parms, 124, 1, "Y");
      writeText(parms, 125, 1, "Y");
      if (decision(parms) != 'N') {
        needsApproval(parms, "HRCY", "HIGH-RISK COUNTRY - DUAL APPROVAL + COMPLIANCE");
      }
    }

    boolean anyWire = paymentType(parms) == 'W' || paymentType(parms) == 'I';
    if (anyWire && amount(parms).compareTo(moneyAt(parms, 151)) >= 0) {
      writeText(parms, 124, 1, "Y");
      if (decision(parms) != 'N') {
        needsApproval(parms, "DUAL", "WIRE AT OR ABOVE DUAL APPROVAL THRESHOLD");
      }
    }

    if (anyWire && charAt(parms, 126) == 'Y') {
      writeText(parms, 124, 1, "Y");
      if (decision(parms) != 'N') {
        needsApproval(parms, "NEWW", "WIRE FROM ACCOUNT OPEN < 30 DAYS");
      }
    }
  }

  private static void completeDecision(byte[] parms) {
    if (decision(parms) == 'D') {
      writeUnsignedNumber(parms, 159, 2, 8);
    } else if (decision(parms) == 'N') {
      writeUnsignedNumber(parms, 159, 2, 4);
    } else {
      writeText(parms, 69, 1, "A");
      writeText(parms, 70, 4, "OKAY");
      writeText(parms, 74, 50, "WITHIN LIMITS");
      writeUnsignedNumber(parms, 159, 2, 0);
    }
  }

  private static byte[] initializedDateParms(byte[] parms) {
    byte[] dateParms = new byte[43];
    Arrays.fill(dateParms, (byte) ' ');
    writeText(dateParms, 0, 4, "DIFF");
    CobolRuntime.copyBytesPadded(parms, 11, dateParms, 4, 8);
    CobolRuntime.copyBytesPadded(parms, 19, dateParms, 12, 8);
    CobolRuntime.writeDisplayDecimal(dateParms, 20, 5, 0, true, false, false, ZERO, false);
    CobolRuntime.writeDisplayDecimal(dateParms, 25, 8, 0, false, false, false, ZERO, false);
    CobolRuntime.writeDisplayDecimal(dateParms, 33, 7, 0, true, false, false, ZERO, false);
    writeText(dateParms, 40, 1, " ");
    CobolRuntime.writeDisplayDecimal(dateParms, 41, 2, 0, false, false, false, ZERO, false);
    return dateParms;
  }

  private static void decline(byte[] parms, String code, String text, int returnCode) {
    writeText(parms, 69, 1, "D");
    writeText(parms, 70, 4, code);
    writeText(parms, 74, 50, text);
    if (returnCode != 0) {
      writeUnsignedNumber(parms, 159, 2, returnCode);
    }
  }

  private static void needsApproval(byte[] parms, String code, String text) {
    writeText(parms, 69, 1, "N");
    writeText(parms, 70, 4, code);
    writeText(parms, 74, 50, text);
  }

  private static BigDecimal amount(byte[] parms) {
    return moneyAt(parms, 1);
  }

  private static BigDecimal moneyAt(byte[] memory, int offset) {
    return CobolRuntime.readComp3(memory, offset, 8, 15, 2, true);
  }

  private static void writeMoney(byte[] memory, int offset, BigDecimal value) {
    CobolRuntime.writeComp3(memory, offset, 8, 15, 2, true, value, false);
  }

  private static BigDecimal displayNumber(byte[] memory, int offset, int digits, boolean signed) {
    return CobolRuntime.readDisplayDecimal(memory, offset, digits, 0, signed, false, false);
  }

  private static void writeUnsignedNumber(byte[] memory, int offset, int digits, int value) {
    CobolRuntime.writeDisplayDecimal(memory, offset, digits, 0, false, false, false,
        BigDecimal.valueOf(value), false);
  }

  private static String alpha(byte[] memory, int offset, int length) {
    return CobolRuntime.readAlpha(memory, offset, length);
  }

  private static char charAt(byte[] memory, int offset) {
    return (char) (CobolRuntime.byteAt(memory, offset) & 0xff);
  }

  private static char paymentType(byte[] parms) {
    return charAt(parms, 0);
  }

  private static char decision(byte[] parms) {
    return charAt(parms, 69);
  }

  private static void writeText(byte[] memory, int offset, int length, String value) {
    CobolRuntime.writeAlpha(memory, offset, length, value);
  }

  private static BigDecimal money(String value) {
    return new BigDecimal(value);
  }

  private static BigDecimal truncateMoney(BigDecimal value) {
    BigInteger units = value.movePointRight(2).setScale(0, RoundingMode.DOWN).toBigInteger();
    units = units.remainder(BigInteger.TEN.pow(15));
    return new BigDecimal(units).movePointLeft(2);
  }

  private static final class LimitRule {
    final char type;
    final char group;
    final BigDecimal perTransaction;
    final BigDecimal daily;

    LimitRule(char type, char group, BigDecimal perTransaction, BigDecimal daily) {
      this.type = type;
      this.group = group;
      this.perTransaction = perTransaction;
      this.daily = daily;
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

  private static final class PaymentLimits {
    char group;
    LimitRule rule;
    BigDecimal projected = ZERO;
    boolean corporate;
  }
}
