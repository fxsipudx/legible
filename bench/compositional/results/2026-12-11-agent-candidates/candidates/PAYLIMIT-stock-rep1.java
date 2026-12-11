import java.math.BigDecimal;
import java.math.BigInteger;
import java.math.RoundingMode;

public class CandidateProgram implements ProgramContract {
  private static final int PARMS_LENGTH = 161;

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

  private static final int MONEY_DIGITS = 15;
  private static final int MONEY_SCALE = 2;
  private static final BigInteger MONEY_UNIT_MODULUS = BigInteger.TEN.pow(MONEY_DIGITS);

  private static final BigDecimal NEW_ACCOUNT_ACH_LIMIT = new BigDecimal("2500.00");
  private static final BigDecimal RETAIL_DUAL_THRESHOLD = new BigDecimal("50000.00");
  private static final BigDecimal CORPORATE_DUAL_THRESHOLD = new BigDecimal("1000000.00");
  private static final BigDecimal CORPORATE_DEFAULT_ACH_LIMIT = new BigDecimal("50000000.00");
  private static final BigDecimal CORPORATE_DEFAULT_WIRE_LIMIT = new BigDecimal("250000000.00");
  private static final BigDecimal UNLIMITED = new BigDecimal("9999999999999.99");
  private static final int NEW_ACCOUNT_DAYS = 30;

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

  private static final String[] HIGH_RISK_COUNTRIES = {
      "AF", "BY", "MM", "VE", "YE", "HT", "SS", "NI", "PH", "CU", "IR", "KP", "SY"
  };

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

  private static final class Evaluation {
    char paymentType;
    BigDecimal amount = BigDecimal.ZERO;
    String segment = "";
    String beneficiaryCountry = "";
    LimitRule limitRule;
    char group = ' ';
    int multiplier = 1;
    char method = 'M';
    boolean corporate;
    boolean newAccount;
    boolean highRiskCountry;
    BigDecimal usedToday = BigDecimal.ZERO;
    BigDecimal projected = BigDecimal.ZERO;
    BigDecimal transactionLimit = BigDecimal.ZERO;
    BigDecimal dailyLimit = BigDecimal.ZERO;
    BigDecimal dailyRemaining = BigDecimal.ZERO;
    BigDecimal dualThreshold = BigDecimal.ZERO;
    char decision = ' ';
    String reasonCode = "";
    String reasonText = "";
    boolean dualApproval;
    boolean complianceReview;
    int returnCode;
  }

  @Override
  public void execute(ProgramContext ctx) {
    byte[] parms = ctx.arg(0, "PAY-LIMIT-PARMS", PARMS_LENGTH);
    Evaluation evaluation = new Evaluation();

    initialise(parms, evaluation);
    if (evaluation.returnCode == 0) {
      setLimits(parms, evaluation, ctx);
      evaluateDeclines(evaluation);
      if (evaluation.decision != 'D') {
        evaluateApprovals(evaluation);
      }
      completeDecision(evaluation);
    }

    writeOutputs(parms, evaluation);
    ctx.returnCode = 0;
  }

  private static void initialise(byte[] parms, Evaluation evaluation) {
    evaluation.paymentType = (char) (parms[PAY_TYPE] & 0xff);
    evaluation.amount = readMoney(parms, AMOUNT);
    evaluation.segment = CobolRuntime.readAlpha(parms, SEGMENT, 2);
    evaluation.beneficiaryCountry = CobolRuntime.readAlpha(parms, BENE_COUNTRY, 2);

    if (evaluation.amount.compareTo(BigDecimal.ZERO) <= 0) {
      decline(evaluation, "AMTZ", "AMOUNT MUST BE GREATER THAN ZERO");
      evaluation.returnCode = 8;
      return;
    }

    for (LimitRule rule : LIMIT_RULES) {
      if (rule.paymentType == evaluation.paymentType) {
        evaluation.limitRule = rule;
        evaluation.group = rule.group;
        return;
      }
    }

    decline(evaluation, "TYPE", "INVALID PAYMENT TYPE");
    evaluation.returnCode = 12;
  }

  private static void setLimits(byte[] parms, Evaluation evaluation, ProgramContext ctx) {
    for (SegmentRule rule : SEGMENT_RULES) {
      if (rule.code.equals(evaluation.segment)) {
        evaluation.multiplier = rule.multiplier;
        evaluation.method = rule.method;
        break;
      }
    }

    switch (evaluation.group) {
      case 'A':
        evaluation.usedToday = readMoney(parms, ACH_USED_TODAY);
        break;
      case 'W':
        evaluation.usedToday = readMoney(parms, WIRE_USED_TODAY);
        break;
      default:
        evaluation.usedToday = readMoney(parms, BOOK_USED_TODAY);
        break;
    }

    if (evaluation.method == 'A') {
      evaluation.corporate = true;
      evaluation.dualThreshold = CORPORATE_DUAL_THRESHOLD;
      switch (evaluation.group) {
        case 'A':
          BigDecimal accountAchLimit = readMoney(parms, ACCT_ACH_LIMIT);
          evaluation.dailyLimit = accountAchLimit.compareTo(BigDecimal.ZERO) > 0
              ? accountAchLimit : CORPORATE_DEFAULT_ACH_LIMIT;
          break;
        case 'W':
          BigDecimal accountWireLimit = readMoney(parms, ACCT_WIRE_LIMIT);
          evaluation.dailyLimit = accountWireLimit.compareTo(BigDecimal.ZERO) > 0
              ? accountWireLimit : CORPORATE_DEFAULT_WIRE_LIMIT;
          break;
        default:
          evaluation.dailyLimit = UNLIMITED;
          break;
      }
      evaluation.transactionLimit = evaluation.dailyLimit;
    } else {
      evaluation.dualThreshold = RETAIL_DUAL_THRESHOLD;
      evaluation.transactionLimit = fitMoney(evaluation.limitRule.perTransaction.multiply(
          BigDecimal.valueOf(evaluation.multiplier)));
      evaluation.dailyLimit = fitMoney(evaluation.limitRule.daily.multiply(
          BigDecimal.valueOf(evaluation.multiplier)));
    }

    if (CobolRuntime.readDisplayDecimal(parms, ACCT_OPEN_DATE, 8, 0, false, false, false)
        .compareTo(BigDecimal.ZERO) > 0) {
      byte[] dateParms = buildDateDifferenceRequest(parms);
      ctx.env.call("DATEUTIL", dateParms);
      int ageDays = CobolRuntime.readDisplayDecimal(dateParms, 33, 7, 0, true, false, false).intValue();
      int dateReturnCode = CobolRuntime.readDisplayDecimal(dateParms, 41, 2, 0, false, false, false).intValue();
      if (dateReturnCode == 0 && ageDays < NEW_ACCOUNT_DAYS) {
        evaluation.newAccount = true;
      }
    }

    if (evaluation.newAccount && evaluation.group == 'A') {
      evaluation.dailyLimit = NEW_ACCOUNT_ACH_LIMIT;
      if (evaluation.transactionLimit.compareTo(NEW_ACCOUNT_ACH_LIMIT) > 0) {
        evaluation.transactionLimit = NEW_ACCOUNT_ACH_LIMIT;
      }
    }

    evaluation.projected = fitMoney(evaluation.usedToday.add(evaluation.amount));
    evaluation.dailyRemaining = fitMoney(evaluation.dailyLimit.subtract(evaluation.usedToday));
    if (evaluation.dailyRemaining.compareTo(BigDecimal.ZERO) < 0) {
      evaluation.dailyRemaining = BigDecimal.ZERO;
    }
  }

  private static byte[] buildDateDifferenceRequest(byte[] parms) {
    byte[] dateParms = new byte[43];
    CobolRuntime.writeRepeatedAlpha(dateParms, 0, dateParms.length, " ");
    CobolRuntime.writeDisplayDecimal(dateParms, 20, 5, 0, true, false, false, BigDecimal.ZERO, false);
    CobolRuntime.writeDisplayDecimal(dateParms, 25, 8, 0, false, false, false, BigDecimal.ZERO, false);
    CobolRuntime.writeDisplayDecimal(dateParms, 33, 7, 0, true, false, false, BigDecimal.ZERO, false);
    CobolRuntime.writeDisplayDecimal(dateParms, 41, 2, 0, false, false, false, BigDecimal.ZERO, false);
    CobolRuntime.writeAlpha(dateParms, 0, 4, "DIFF");
    CobolRuntime.copyBytesPadded(parms, ACCT_OPEN_DATE, dateParms, 4, 8);
    CobolRuntime.copyBytesPadded(parms, BUSINESS_DATE, dateParms, 12, 8);
    return dateParms;
  }

  private static void evaluateDeclines(Evaluation evaluation) {
    if (evaluation.newAccount && evaluation.group == 'A'
        && evaluation.projected.compareTo(NEW_ACCOUNT_ACH_LIMIT) > 0) {
      decline(evaluation, "LNEW", "NEW ACCOUNT ACH LIMIT 2,500 PER DAY EXCEEDED");
    } else if (evaluation.amount.compareTo(evaluation.transactionLimit) > 0 && evaluation.corporate) {
      needsApproval(evaluation, "LOVR", "ACCOUNT LIMIT EXCEEDED - TREASURY OVERRIDE");
      evaluation.dualApproval = true;
    } else if (evaluation.amount.compareTo(evaluation.transactionLimit) > 0) {
      decline(evaluation, "LTXN", "PER-TRANSACTION LIMIT EXCEEDED");
    } else if (evaluation.projected.compareTo(evaluation.dailyLimit) > 0 && evaluation.corporate) {
      needsApproval(evaluation, "LOVR", "DAILY ACCOUNT LIMIT EXCEEDED - OVERRIDE");
      evaluation.dualApproval = true;
    } else if (evaluation.projected.compareTo(evaluation.dailyLimit) > 0) {
      decline(evaluation, "LDAY", "DAILY AGGREGATE LIMIT EXCEEDED");
    }
  }

  private static void evaluateApprovals(Evaluation evaluation) {
    if (evaluation.paymentType == 'I') {
      for (String country : HIGH_RISK_COUNTRIES) {
        if (country.equals(evaluation.beneficiaryCountry)) {
          evaluation.highRiskCountry = true;
          break;
        }
      }
    }

    if (evaluation.highRiskCountry) {
      evaluation.dualApproval = true;
      evaluation.complianceReview = true;
      if (evaluation.decision != 'N') {
        needsApproval(evaluation, "HRCY", "HIGH-RISK COUNTRY - DUAL APPROVAL + COMPLIANCE");
      }
    }

    if (isWire(evaluation.paymentType)
        && evaluation.amount.compareTo(evaluation.dualThreshold) >= 0) {
      evaluation.dualApproval = true;
      if (evaluation.decision != 'N') {
        needsApproval(evaluation, "DUAL", "WIRE AT OR ABOVE DUAL APPROVAL THRESHOLD");
      }
    }

    if (isWire(evaluation.paymentType) && evaluation.newAccount) {
      evaluation.dualApproval = true;
      if (evaluation.decision != 'N') {
        needsApproval(evaluation, "NEWW", "WIRE FROM ACCOUNT OPEN < 30 DAYS");
      }
    }
  }

  private static void completeDecision(Evaluation evaluation) {
    if (evaluation.decision == 'D') {
      evaluation.returnCode = 8;
    } else if (evaluation.decision == 'N') {
      evaluation.returnCode = 4;
    } else {
      evaluation.decision = 'A';
      evaluation.reasonCode = "OKAY";
      evaluation.reasonText = "WITHIN LIMITS";
      evaluation.returnCode = 0;
    }
  }

  private static void writeOutputs(byte[] parms, Evaluation evaluation) {
    CobolRuntime.writeAlpha(parms, DECISION, 1, String.valueOf(evaluation.decision));
    CobolRuntime.writeAlpha(parms, REASON_CODE, 4, evaluation.reasonCode);
    CobolRuntime.writeAlpha(parms, REASON_TEXT, 50, evaluation.reasonText);
    CobolRuntime.writeAlpha(parms, DUAL_APPROVAL_FLAG, 1, evaluation.dualApproval ? "Y" : "N");
    CobolRuntime.writeAlpha(parms, COMPLIANCE_FLAG, 1, evaluation.complianceReview ? "Y" : "N");
    CobolRuntime.writeAlpha(parms, NEW_ACCT_FLAG, 1, evaluation.newAccount ? "Y" : "N");
    writeMoney(parms, TXN_LIMIT, evaluation.transactionLimit);
    writeMoney(parms, DAILY_LIMIT, evaluation.dailyLimit);
    writeMoney(parms, DAILY_REMAINING, evaluation.dailyRemaining);
    writeMoney(parms, DUAL_THRESHOLD, evaluation.dualThreshold);
    CobolRuntime.writeDisplayDecimal(parms, RETURN_CODE, 2, 0, false, false, false,
        BigDecimal.valueOf(evaluation.returnCode), false);
  }

  private static void decline(Evaluation evaluation, String code, String text) {
    evaluation.decision = 'D';
    evaluation.reasonCode = code;
    evaluation.reasonText = text;
  }

  private static void needsApproval(Evaluation evaluation, String code, String text) {
    evaluation.decision = 'N';
    evaluation.reasonCode = code;
    evaluation.reasonText = text;
  }

  private static boolean isWire(char paymentType) {
    return paymentType == 'W' || paymentType == 'I';
  }

  private static BigDecimal readMoney(byte[] memory, int offset) {
    return CobolRuntime.readComp3(memory, offset, 8, MONEY_DIGITS, MONEY_SCALE, true);
  }

  private static void writeMoney(byte[] memory, int offset, BigDecimal value) {
    CobolRuntime.writeComp3(memory, offset, 8, MONEY_DIGITS, MONEY_SCALE, true, value, false);
  }

  private static BigDecimal fitMoney(BigDecimal value) {
    if (value == null) return BigDecimal.ZERO;
    BigInteger units = value.movePointRight(MONEY_SCALE).setScale(0, RoundingMode.DOWN).toBigInteger();
    BigInteger magnitude = units.abs().mod(MONEY_UNIT_MODULUS);
    if (units.signum() < 0) magnitude = magnitude.negate();
    BigDecimal fitted = new BigDecimal(magnitude, MONEY_SCALE);
    return fitted.signum() == 0 ? BigDecimal.ZERO : fitted;
  }
}
