import java.math.BigDecimal;

/**
 * Behaviorally equivalent Java translation of the DELQBKT delinquency rules module.
 * The linkage area remains byte-oriented because several fields use COBOL packed decimal.
 */
public class CandidateProgram implements ProgramContract {
  private static final int PARM_LENGTH = 61;

  private static final int FUNCTION = 0;
  private static final int PRODUCT_CODE = 4;
  private static final int CATEGORY = 8;
  private static final int CURRENT_STATUS = 10;
  private static final int DAYS_PAST_DUE = 11;
  private static final int PRIOR_DPD = 15;
  private static final int INSTALLMENT_AMT = 19;
  private static final int INSTALL_DAYS_LATE = 26;
  private static final int FEE_ASSESSED_FLAG = 30;
  private static final int STATE = 31;
  private static final int BUCKET = 33;
  private static final int BUCKET_DESC = 34;
  private static final int NEW_STATUS = 44;
  private static final int BUREAU_FLAG = 45;
  private static final int NONACCRUAL_FLAG = 46;
  private static final int CHARGEOFF_FLAG = 47;
  private static final int ALERT_FLAG = 48;
  private static final int ALERT_SEVERITY = 49;
  private static final int CROSSED_30 = 50;
  private static final int CROSSED_60 = 51;
  private static final int CROSSED_90 = 52;
  private static final int ASSESS_FEE_FLAG = 53;
  private static final int LATE_FEE_AMT = 54;
  private static final int RETURN_CODE = 59;

  private static final int DELINQUENT_DPD = 30;
  private static final int BUREAU_DPD = 30;
  private static final int NONACCRUAL_DPD = 90;
  private static final int CHARGEOFF_CLOSED_END_DPD = 120;
  private static final int CHARGEOFF_OPEN_END_DPD = 180;
  private static final int GRACE_DAYS = 15;

  private static final BigDecimal CONSUMER_MIN_FEE = new BigDecimal("15.00");
  private static final BigDecimal CONSUMER_FEE_PERCENT = new BigDecimal("5.00");
  private static final BigDecimal CONSUMER_MAX_FEE = new BigDecimal("40.00");
  private static final BigDecimal COMMERCIAL_FEE_PERCENT = new BigDecimal("5.00");
  private static final BigDecimal COMMERCIAL_MIN_FEE = new BigDecimal("100.00");
  private static final BigDecimal ONE_HUNDRED = new BigDecimal("100");

  private static final String[] BUCKET_LOW = {"0000", "0001", "0030", "0060", "0090", "0120"};
  private static final String[] BUCKET_HIGH = {"0000", "0029", "0059", "0089", "0119", "9999"};
  private static final String[] BUCKET_CODE = {"0", "1", "2", "3", "4", "5"};
  private static final String[] BUCKET_DESCRIPTION = {
      "CURRENT   ", "DPD 1-29  ", "DPD 30-59 ", "DPD 60-89 ", "DPD 90-119", "DPD 120+  "
  };

  private static final String[] CAP_STATE = {"CA", "MA", "NC", "NY", "CO"};
  private static final BigDecimal[] CAP_MAX_AMOUNT = {
      new BigDecimal("10.00"), new BigDecimal("10.00"), new BigDecimal("15.00"),
      new BigDecimal("25.00"), new BigDecimal("25.00")
  };
  private static final BigDecimal[] CAP_MAX_PERCENT = {
      BigDecimal.ZERO, BigDecimal.ZERO, new BigDecimal("4.00"), BigDecimal.ZERO, BigDecimal.ZERO
  };

  @Override
  public void execute(ProgramContext ctx) {
    byte[] parms = ctx.arg(0, "DELQ-PARMS", PARM_LENGTH);
    ctx.returnCode = 0;

    initializeOutputs(parms);

    boolean openEnd = text(parms, CATEGORY, 2).equals("LC");
    Boolean commercial = classifyProduct(text(parms, PRODUCT_CODE, 4));
    if (commercial == null) {
      writeReturnCode(parms, 12);
      return;
    }

    String function = text(parms, FUNCTION, 4);
    if (function.equals("AGE ")) {
      ageLoan(parms, openEnd, commercial);
    } else if (function.equals("LFEE")) {
      assessLateFee(parms, commercial);
    } else {
      writeReturnCode(parms, 12);
    }
  }

  private static Boolean classifyProduct(String productCode) {
    if (productCode.equals("LPER")) {
      return false;
    }
    if (productCode.equals("LNTM") || productCode.equals("LLOC") || productCode.equals("LCRE")) {
      return true;
    }
    return null;
  }

  private static void initializeOutputs(byte[] parms) {
    writeReturnCode(parms, 0);
    alpha(parms, BUCKET, 1, " ");
    alpha(parms, BUCKET_DESC, 10, "");
    alpha(parms, NEW_STATUS, 1, text(parms, CURRENT_STATUS, 1));
    alpha(parms, BUREAU_FLAG, 1, "N");
    alpha(parms, NONACCRUAL_FLAG, 1, "N");
    alpha(parms, CHARGEOFF_FLAG, 1, "N");
    alpha(parms, ALERT_FLAG, 1, "N");
    alpha(parms, ALERT_SEVERITY, 1, " ");
    alpha(parms, CROSSED_30, 1, "N");
    alpha(parms, CROSSED_60, 1, "N");
    alpha(parms, CROSSED_90, 1, "N");
    alpha(parms, ASSESS_FEE_FLAG, 1, "N");
    CobolRuntime.writeComp3(parms, LATE_FEE_AMT, 5, 9, 2, true, BigDecimal.ZERO, false);
  }

  private static void ageLoan(byte[] parms, boolean openEnd, boolean commercial) {
    setBucket(parms);

    String currentStatus = text(parms, CURRENT_STATUS, 1);
    if (currentStatus.equals("P") || currentStatus.equals("C") || currentStatus.equals("F")) {
      return;
    }

    setCrossingFlags(parms);
    applyStatusRules(parms, openEnd, commercial, currentStatus);
    applyCollectionsAlert(parms);
  }

  private static void setBucket(byte[] parms) {
    int daysPastDue = number(parms, DAYS_PAST_DUE, 4);
    for (int i = 0; i < BUCKET_CODE.length; i++) {
      int low = Integer.parseInt(BUCKET_LOW[i]);
      int high = Integer.parseInt(BUCKET_HIGH[i]);
      if (daysPastDue >= low && daysPastDue <= high) {
        alpha(parms, BUCKET, 1, BUCKET_CODE[i]);
        alpha(parms, BUCKET_DESC, 10, BUCKET_DESCRIPTION[i]);
        return;
      }
    }
    alpha(parms, BUCKET, 1, "5");
    alpha(parms, BUCKET_DESC, 10, "DPD 120+  ");
  }

  private static void setCrossingFlags(byte[] parms) {
    int priorDpd = number(parms, PRIOR_DPD, 4);
    int daysPastDue = number(parms, DAYS_PAST_DUE, 4);
    if (priorDpd < 30 && daysPastDue >= 30) {
      alpha(parms, CROSSED_30, 1, "Y");
    }
    if (priorDpd < 60 && daysPastDue >= 60) {
      alpha(parms, CROSSED_60, 1, "Y");
    }
    if (priorDpd < 90 && daysPastDue >= 90) {
      alpha(parms, CROSSED_90, 1, "Y");
    }
  }

  private static void applyStatusRules(byte[] parms, boolean openEnd, boolean commercial, String currentStatus) {
    int daysPastDue = number(parms, DAYS_PAST_DUE, 4);

    if (daysPastDue >= BUREAU_DPD) {
      alpha(parms, BUREAU_FLAG, 1, "Y");
    }

    if (!commercial && !openEnd && daysPastDue >= CHARGEOFF_CLOSED_END_DPD) {
      alpha(parms, CHARGEOFF_FLAG, 1, "Y");
      alpha(parms, NEW_STATUS, 1, "C");
    } else if (!commercial && openEnd && daysPastDue >= CHARGEOFF_OPEN_END_DPD) {
      alpha(parms, CHARGEOFF_FLAG, 1, "Y");
      alpha(parms, NEW_STATUS, 1, "C");
    } else if (commercial && daysPastDue >= NONACCRUAL_DPD) {
      alpha(parms, NEW_STATUS, 1, "N");
      if (!currentStatus.equals("N")) {
        alpha(parms, NONACCRUAL_FLAG, 1, "Y");
      }
    } else if (currentStatus.equals("N")) {
      alpha(parms, NEW_STATUS, 1, "N");
    } else if (daysPastDue >= DELINQUENT_DPD) {
      alpha(parms, NEW_STATUS, 1, "D");
    } else {
      alpha(parms, NEW_STATUS, 1, "A");
    }
  }

  private static void applyCollectionsAlert(byte[] parms) {
    if (text(parms, CHARGEOFF_FLAG, 1).equals("Y")) {
      alpha(parms, ALERT_FLAG, 1, "Y");
      alpha(parms, ALERT_SEVERITY, 1, "C");
    } else if (text(parms, NONACCRUAL_FLAG, 1).equals("Y")) {
      alpha(parms, ALERT_FLAG, 1, "Y");
      alpha(parms, ALERT_SEVERITY, 1, "H");
    } else if (text(parms, CROSSED_90, 1).equals("Y")) {
      alpha(parms, ALERT_FLAG, 1, "Y");
      alpha(parms, ALERT_SEVERITY, 1, "H");
    } else if (text(parms, CROSSED_60, 1).equals("Y")) {
      alpha(parms, ALERT_FLAG, 1, "Y");
      alpha(parms, ALERT_SEVERITY, 1, "M");
    }
  }

  private static void assessLateFee(byte[] parms, boolean commercial) {
    if (text(parms, FEE_ASSESSED_FLAG, 1).equals("Y")) {
      return;
    }

    String currentStatus = text(parms, CURRENT_STATUS, 1);
    if (currentStatus.equals("F") || currentStatus.equals("N")
        || currentStatus.equals("C") || currentStatus.equals("P")) {
      return;
    }
    if (number(parms, INSTALL_DAYS_LATE, 4) <= GRACE_DAYS) {
      return;
    }

    BigDecimal installment = installmentAmount(parms);
    if (installment.compareTo(BigDecimal.ZERO) <= 0) {
      return;
    }

    BigDecimal fee;
    if (commercial) {
      fee = roundedPackedFee(installment, COMMERCIAL_FEE_PERCENT);
      if (fee.compareTo(COMMERCIAL_MIN_FEE) < 0) {
        fee = COMMERCIAL_MIN_FEE;
      }
    } else {
      BigDecimal percentFee = roundedPackedFee(installment, CONSUMER_FEE_PERCENT);
      fee = percentFee.compareTo(CONSUMER_MIN_FEE) > 0 ? percentFee : CONSUMER_MIN_FEE;
      if (fee.compareTo(CONSUMER_MAX_FEE) > 0) {
        fee = CONSUMER_MAX_FEE;
      }
      fee = applyStateCap(fee, installment, text(parms, STATE, 2));
    }

    CobolRuntime.writeComp3(parms, LATE_FEE_AMT, 5, 9, 2, true, fee, false);
    alpha(parms, ASSESS_FEE_FLAG, 1, "Y");
  }

  private static BigDecimal applyStateCap(BigDecimal fee, BigDecimal installment, String state) {
    BigDecimal cappedFee = fee;
    for (int i = 0; i < CAP_STATE.length; i++) {
      if (!CAP_STATE[i].equals(state)) {
        continue;
      }
      if (cappedFee.compareTo(CAP_MAX_AMOUNT[i]) > 0) {
        cappedFee = CAP_MAX_AMOUNT[i];
      }
      if (CAP_MAX_PERCENT[i].compareTo(BigDecimal.ZERO) > 0) {
        BigDecimal percentCap = roundedPackedFee(installment, CAP_MAX_PERCENT[i]);
        if (cappedFee.compareTo(percentCap) > 0) {
          cappedFee = percentCap;
        }
      }
      break;
    }
    return cappedFee;
  }

  private static BigDecimal roundedPackedFee(BigDecimal installment, BigDecimal percent) {
    BigDecimal rawFee = installment.multiply(percent).divide(ONE_HUNDRED);
    byte[] packed = new byte[5];
    CobolRuntime.writeComp3(packed, 0, 5, 9, 2, true, rawFee, true);
    return CobolRuntime.readComp3(packed, 0, 5, 9, 2, true);
  }

  private static BigDecimal installmentAmount(byte[] parms) {
    return CobolRuntime.readComp3(parms, INSTALLMENT_AMT, 7, 13, 2, true);
  }

  private static int number(byte[] parms, int offset, int digits) {
    return CobolRuntime.readDisplayDecimal(parms, offset, digits, 0, false, false, false).intValue();
  }

  private static String text(byte[] parms, int offset, int length) {
    return CobolRuntime.readAlpha(parms, offset, length);
  }

  private static void alpha(byte[] parms, int offset, int length, String value) {
    CobolRuntime.writeAlpha(parms, offset, length, value);
  }

  private static void writeReturnCode(byte[] parms, int value) {
    CobolRuntime.writeDisplayDecimal(parms, RETURN_CODE, 2, 0, false, false, false,
        BigDecimal.valueOf(value), false);
  }
}
