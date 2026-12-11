import java.math.BigDecimal;

public class CandidateProgram implements ProgramContract {
  private static final int PAY_TYPE = 0;
  private static final int AMOUNT = 2;
  private static final int REQUEST_DATE = 10;
  private static final int REQUEST_TIME = 18;
  private static final int BUSINESS_DATE = 22;
  private static final int ACH_CUTOFF = 30;
  private static final int SDACH_CUTOFF = 34;
  private static final int WIRE_CUTOFF = 38;
  private static final int EFFECTIVE_TYPE = 42;
  private static final int PROCESS_DATE = 43;
  private static final int SETTLE_DATE = 51;
  private static final int CUTOFF_APPLIED = 59;
  private static final int ROLLED_FLAG = 63;
  private static final int REASON_CODE = 64;
  private static final int REASON_TEXT = 68;
  private static final int CUT_RETURN_CODE = 108;

  private static final int DEFAULT_ACH_CUTOFF = 1600;
  private static final int DEFAULT_SDACH_CUTOFF = 1430;
  private static final int DEFAULT_WIRE_CUTOFF = 1745;
  private static final int INTL_CUTOFF = 1500;
  private static final BigDecimal SDACH_ENTRY_LIMIT = new BigDecimal("1000000.00");

  private byte[] parms;
  private ProgramContext ctx;
  private int startDate;
  private int settleDays;
  private boolean requestIsToday;

  @Override
  public void execute(ProgramContext context) {
    ctx = context;
    parms = ctx.arg(0, "CUTOFF-PARMS", 110);

    initialise();
    if (returnCode() == 12) {
      finish();
      return;
    }

    rollStartDate();
    if (returnCode() == 12) {
      finish();
      return;
    }

    switch (payType()) {
      case "B":
        bookTransfer();
        break;
      case "S":
        sameDayAch();
        break;
      case "A":
        standardAch();
        break;
      case "W":
        domesticWire();
        break;
      case "I":
        internationalWire();
        break;
      default:
        break;
    }

    if (numeric(PROCESS_DATE, 8) != numeric(REQUEST_DATE, 8)
        || !alpha(EFFECTIVE_TYPE, 1).equals(payType())) {
      writeAlpha(ROLLED_FLAG, 1, "Y");
      writeNumeric(CUT_RETURN_CODE, 2, 4);
    }
    if (alpha(REASON_CODE, 4).trim().isEmpty()) {
      writeReason("SAME", "PROCESSED ON REQUESTED DATE");
    }
    finish();
  }

  private void initialise() {
    writeNumeric(CUT_RETURN_CODE, 2, 0);
    writeNumeric(PROCESS_DATE, 8, 0);
    writeNumeric(SETTLE_DATE, 8, 0);
    writeNumeric(CUTOFF_APPLIED, 4, 0);
    writeAlpha(ROLLED_FLAG, 1, "N");
    writeAlpha(REASON_CODE, 4, "");
    writeAlpha(REASON_TEXT, 40, "");
    writeAlpha(EFFECTIVE_TYPE, 1, payType());

    String type = payType();
    if (!type.equals("B") && !type.equals("A") && !type.equals("S")
        && !type.equals("W") && !type.equals("I")) {
      writeNumeric(CUT_RETURN_CODE, 2, 12);
      writeReason("TYPE", "INVALID PAYMENT TYPE");
    }
    if (numeric(BUSINESS_DATE, 8) == 0) {
      writeNumeric(CUT_RETURN_CODE, 2, 12);
      writeReason("BDAT", "BUSINESS DATE NOT SUPPLIED");
    }

    if (numeric(ACH_CUTOFF, 4) == 0) writeNumeric(ACH_CUTOFF, 4, DEFAULT_ACH_CUTOFF);
    if (numeric(SDACH_CUTOFF, 4) == 0) writeNumeric(SDACH_CUTOFF, 4, DEFAULT_SDACH_CUTOFF);
    if (numeric(WIRE_CUTOFF, 4) == 0) writeNumeric(WIRE_CUTOFF, 4, DEFAULT_WIRE_CUTOFF);
  }

  private void rollStartDate() {
    if (numeric(REQUEST_DATE, 8) == 0) {
      writeNumeric(REQUEST_DATE, 8, numeric(BUSINESS_DATE, 8));
    }

    startDate = numeric(REQUEST_DATE, 8);
    if (numeric(REQUEST_DATE, 8) < numeric(BUSINESS_DATE, 8)) {
      startDate = numeric(BUSINESS_DATE, 8);
      writeReason("BKDT", "BACK VALUE NOT PERMITTED - BUSINESS DATE");
    }

    DateResult rolled = addBusinessDays(startDate, 0);
    if (!rolled.ok) {
      writeNumeric(CUT_RETURN_CODE, 2, 12);
      writeReason("DATE", "INVALID REQUESTED DATE");
      return;
    }
    if (rolled.date != startDate) {
      startDate = rolled.date;
      writeReason("NBDR", "NON-BUSINESS DAY - ROLLED FORWARD");
    }
    requestIsToday = startDate == numeric(BUSINESS_DATE, 8);
  }

  private void bookTransfer() {
    writeNumeric(PROCESS_DATE, 8, startDate);
    settleDays = 0;
    writeNumeric(SETTLE_DATE, 8, numeric(PROCESS_DATE, 8));
  }

  private void sameDayAch() {
    BigDecimal amount = CobolRuntime.readComp3(parms, AMOUNT, 8, 15, 2, true);
    if (amount.compareTo(SDACH_ENTRY_LIMIT) > 0) {
      writeAlpha(EFFECTIVE_TYPE, 1, "A");
      standardAch();
      writeReason("SDLM", "OVER SDACH ENTRY LIMIT - STANDARD ACH");
    } else if (requestIsToday && numeric(REQUEST_TIME, 4) > numeric(SDACH_CUTOFF, 4)) {
      writeAlpha(EFFECTIVE_TYPE, 1, "A");
      standardAch();
      if (!alpha(REASON_CODE, 4).equals("PCUT")) {
        writeReason("SDCT", "AFTER SDACH CUTOFF - STANDARD ACH");
      }
    } else {
      writeNumeric(CUTOFF_APPLIED, 4, numeric(SDACH_CUTOFF, 4));
      writeNumeric(PROCESS_DATE, 8, startDate);
      settleDays = 0;
      settleDate();
    }
  }

  private void standardAch() {
    writeNumeric(CUTOFF_APPLIED, 4, numeric(ACH_CUTOFF, 4));
    writeNumeric(PROCESS_DATE, 8, startDate);
    if (requestIsToday && numeric(REQUEST_TIME, 4) > numeric(ACH_CUTOFF, 4)) {
      nextBusinessDay();
      writeReason("PCUT", "AFTER ACH CUTOFF - NEXT BUSINESS DAY");
    }
    settleDays = 1;
    settleDate();
  }

  private void domesticWire() {
    writeNumeric(CUTOFF_APPLIED, 4, numeric(WIRE_CUTOFF, 4));
    writeNumeric(PROCESS_DATE, 8, startDate);
    if (requestIsToday && numeric(REQUEST_TIME, 4) > numeric(WIRE_CUTOFF, 4)) {
      nextBusinessDay();
      writeReason("PCUT", "AFTER FEDWIRE CUTOFF - NEXT BUSINESS DAY");
    }
    settleDays = 0;
    settleDate();
  }

  private void internationalWire() {
    writeNumeric(CUTOFF_APPLIED, 4, INTL_CUTOFF);
    writeNumeric(PROCESS_DATE, 8, startDate);
    if (requestIsToday && numeric(REQUEST_TIME, 4) > INTL_CUTOFF) {
      nextBusinessDay();
      writeReason("PCUT", "AFTER INTL WIRE CUTOFF - NEXT BUSINESS DAY");
    }
    settleDays = 2;
    settleDate();
  }

  private void nextBusinessDay() {
    DateResult result = addBusinessDays(numeric(PROCESS_DATE, 8), 1);
    writeNumeric(PROCESS_DATE, 8, result.date);
  }

  private void settleDate() {
    if (settleDays == 0) {
      writeNumeric(SETTLE_DATE, 8, numeric(PROCESS_DATE, 8));
    } else {
      DateResult result = addBusinessDays(numeric(PROCESS_DATE, 8), settleDays);
      writeNumeric(SETTLE_DATE, 8, result.date);
    }
  }

  private DateResult addBusinessDays(int date, int days) {
    byte[] dateParms = new byte[43];
    CobolRuntime.fill(dateParms, 0, 43, (byte) ' ');
    CobolRuntime.writeAlpha(dateParms, 0, 4, "ADDB");
    CobolRuntime.writeDisplayDecimal(dateParms, 4, 8, 0, false, false, false,
        BigDecimal.valueOf(date), false);
    CobolRuntime.writeDisplayDecimal(dateParms, 12, 8, 0, false, false, false,
        BigDecimal.ZERO, false);
    CobolRuntime.writeDisplayDecimal(dateParms, 20, 5, 0, true, false, false,
        BigDecimal.valueOf(days), false);
    CobolRuntime.writeDisplayDecimal(dateParms, 25, 8, 0, false, false, false,
        BigDecimal.ZERO, false);
    CobolRuntime.writeDisplayDecimal(dateParms, 33, 7, 0, true, false, false,
        BigDecimal.ZERO, false);
    CobolRuntime.writeDisplayDecimal(dateParms, 41, 2, 0, false, false, false,
        BigDecimal.ZERO, false);

    ctx.env.call("DATEUTIL", dateParms);

    int resultDate = CobolRuntime.readDisplayDecimal(dateParms, 25, 8, 0, false, false, false).intValue();
    int resultCode = CobolRuntime.readDisplayDecimal(dateParms, 41, 2, 0, false, false, false).intValue();
    return new DateResult(resultDate, resultCode == 0);
  }

  private void finish() {
    ctx.returnCode = 0;
  }

  private int returnCode() {
    return numeric(CUT_RETURN_CODE, 2);
  }

  private String payType() {
    return alpha(PAY_TYPE, 1);
  }

  private int numeric(int offset, int digits) {
    return CobolRuntime.readDisplayDecimal(parms, offset, digits, 0, false, false, false).intValue();
  }

  private void writeNumeric(int offset, int digits, int value) {
    CobolRuntime.writeDisplayDecimal(parms, offset, digits, 0, false, false, false,
        BigDecimal.valueOf(value), false);
  }

  private String alpha(int offset, int length) {
    return CobolRuntime.readAlpha(parms, offset, length);
  }

  private void writeAlpha(int offset, int length, String value) {
    CobolRuntime.writeAlpha(parms, offset, length, value);
  }

  private void writeReason(String code, String text) {
    writeAlpha(REASON_CODE, 4, code);
    writeAlpha(REASON_TEXT, 40, text);
  }

  private static final class DateResult {
    final int date;
    final boolean ok;

    DateResult(int date, boolean ok) {
      this.date = date;
      this.ok = ok;
    }
  }
}
