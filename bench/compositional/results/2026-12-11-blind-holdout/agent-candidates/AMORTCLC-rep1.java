import java.math.BigDecimal;
import java.math.BigInteger;
import java.math.RoundingMode;

/**
 * Loan amortization rule module translated from AMORTCLC.
 *
 * The public methods express the business logic in ordinary Java.  The small fixed-point
 * helper at the bottom models the byte-level decimal storage used by the COBOL linkage.
 */
public class CandidateProgram implements ProgramContract {
  private static final int FUNCTION = 0;
  private static final int PRINCIPAL = 4;
  private static final int ANNUAL_RATE = 12;
  private static final int ACCRUAL_BASIS = 21;
  private static final int PAYMENT_FREQ = 22;
  private static final int TERM_MONTHS = 23;
  private static final int AMORT_MONTHS = 26;
  private static final int IO_MONTHS = 29;
  private static final int PERIOD_NUMBER = 32;
  private static final int PAYMENT_AMT = 35;
  private static final int PERIODIC_RATE = 43;
  private static final int NUM_PAYMENTS = 52;
  private static final int NUM_AMORT_PAYMENTS = 55;
  private static final int IO_PAYMENT_AMT = 58;
  private static final int FINAL_PAYMENT_AMT = 66;
  private static final int BALLOON_AMT = 74;
  private static final int TOTAL_INTEREST = 82;
  private static final int MAX_PRINCIPAL = 90;
  private static final int LINE_TYPE = 98;
  private static final int LINE_BEGIN_BAL = 99;
  private static final int LINE_PAYMENT = 107;
  private static final int LINE_INTEREST = 115;
  private static final int LINE_PRINCIPAL = 123;
  private static final int LINE_END_BAL = 131;
  private static final int RETURN_CODE = 139;

  private static final BigDecimal CENT = new BigDecimal("0.01");

  @Override
  public void execute(ProgramContext ctx) {
    byte[] parms = ctx.arg(0, "AMORT-PARMS", 141);
    Amortization calculation = new Amortization(parms);
    calculation.execute();
    ctx.returnCode = 0;
  }

  private static final class Amortization {
    private final byte[] parms;

    private final String function;
    private final BigDecimal principal;
    private final BigDecimal annualRate;
    private final String accrualBasis;
    private final String paymentFrequency;
    private final int termMonths;
    private final int amortizationMonths;
    private final int interestOnlyMonths;
    private final int requestedPeriod;
    private BigDecimal paymentAmount;

    private BigDecimal periodicRate = BigDecimal.ZERO;
    private int numberOfPayments;
    private int numberOfAmortizationPayments;
    private int interestOnlyPeriods;
    private int monthsPerPeriod;
    private boolean balloon;
    private int returnCode;

    private BigDecimal balance = cents(BigDecimal.ZERO);
    private BigDecimal interest = cents(BigDecimal.ZERO);
    private BigDecimal principalPortion = cents(BigDecimal.ZERO);
    private BigDecimal periodPayment = cents(BigDecimal.ZERO);
    private String periodType = " ";
    private BigDecimal totalInterest = cents(BigDecimal.ZERO);

    Amortization(byte[] parms) {
      this.parms = parms;
      this.function = CobolRuntime.readAlpha(parms, FUNCTION, 4);
      this.principal = readMoney(parms, PRINCIPAL);
      this.annualRate = CobolRuntime.readDisplayDecimal(parms, ANNUAL_RATE, 9, 6, false, false, false);
      this.accrualBasis = CobolRuntime.readAlpha(parms, ACCRUAL_BASIS, 1);
      this.paymentFrequency = CobolRuntime.readAlpha(parms, PAYMENT_FREQ, 1);
      this.termMonths = readUnsignedDisplay(parms, TERM_MONTHS, 3);
      this.amortizationMonths = readUnsignedDisplay(parms, AMORT_MONTHS, 3);
      this.interestOnlyMonths = readUnsignedDisplay(parms, IO_MONTHS, 3);
      this.requestedPeriod = readUnsignedDisplay(parms, PERIOD_NUMBER, 3);
      this.paymentAmount = readMoney(parms, PAYMENT_AMT);
    }

    void execute() {
      initializeOutput();
      if (!inputIsValid()) {
        setReturnCode(12);
        return;
      }
      setPeriodicRate();
      setPeriodCounts();

      if (isPaymentCalculation()) {
        calculatePayment();
        runSchedule();
      } else if (isLineCalculation()) {
        calculatePayment();
        scheduleLine();
      } else if (isMaximumPrincipalCalculation()) {
        maximumPrincipal();
      } else {
        setReturnCode(12);
      }
    }

    private boolean inputIsValid() {
      if (termMonths == 0) return false;
      if (annualRate.compareTo(new BigDecimal("100")) > 0) return false;
      if (!isMonthly() && !isQuarterly()) return false;
      if (interestOnlyMonths >= termMonths) return false;
      if (isMaximumPrincipalCalculation() && paymentAmount.signum() <= 0) return false;
      if (!isMaximumPrincipalCalculation() && principal.signum() <= 0) return false;
      return !isLineCalculation() || requestedPeriod != 0;
    }

    private void setPeriodicRate() {
      monthsPerPeriod = isQuarterly() ? 3 : 1;
      BigDecimal months = BigDecimal.valueOf(monthsPerPeriod);
      BigDecimal rateOverYear = CobolRuntime.decimalDivide(annualRate, new BigDecimal("100"));
      if ("A".equals(accrualBasis)) {
        periodicRate = CobolRuntime.decimalDivide(
            CobolRuntime.decimalDivide(rateOverYear.multiply(new BigDecimal("365")), new BigDecimal("360"))
                .multiply(months),
            new BigDecimal("12"));
      } else {
        periodicRate = CobolRuntime.decimalDivide(rateOverYear.multiply(months), new BigDecimal("12"));
      }
      periodicRate = fixed(periodicRate, 16, 15, false, true);
      writeComp3(parms, PERIODIC_RATE, 9, 16, 15, false, periodicRate, false);
    }

    private void setPeriodCounts() {
      numberOfPayments = divideForInteger(BigDecimal.valueOf(termMonths), monthsPerPeriod);
      interestOnlyPeriods = divideForInteger(BigDecimal.valueOf(interestOnlyMonths), monthsPerPeriod);
      if (amortizationMonths == 0) {
        numberOfAmortizationPayments = fitInteger(numberOfPayments - interestOnlyPeriods);
      } else {
        numberOfAmortizationPayments = divideForInteger(BigDecimal.valueOf(amortizationMonths), monthsPerPeriod);
      }
      balloon = interestOnlyPeriods + numberOfAmortizationPayments > numberOfPayments;
      writeUnsignedDisplay(parms, NUM_PAYMENTS, 3, numberOfPayments);
      writeUnsignedDisplay(parms, NUM_AMORT_PAYMENTS, 3, numberOfAmortizationPayments);
    }

    private void calculatePayment() {
      BigDecimal ioPayment = fixed(principal.multiply(periodicRate), 15, 2, true, true);
      writeMoney(parms, IO_PAYMENT_AMT, ioPayment);

      BigDecimal rawPayment;
      if (periodicRate.signum() == 0) {
        rawPayment = fixed(
            CobolRuntime.decimalDivide(principal, BigDecimal.valueOf(numberOfAmortizationPayments)),
            21, 8, true, false);
      } else {
        BigDecimal factor = computeFactor();
        BigDecimal numerator = principal.multiply(periodicRate).multiply(factor);
        BigDecimal denominator = factor.subtract(BigDecimal.ONE);
        rawPayment = fixed(CobolRuntime.decimalDivide(numerator, denominator), 21, 8, true, false);
      }

      BigDecimal centsPayment = fixed(rawPayment, 15, 2, true, false);
      if (rawPayment.compareTo(centsPayment) > 0) {
        centsPayment = fixed(centsPayment.add(CENT), 15, 2, true, false);
      }
      paymentAmount = centsPayment;
      writeMoney(parms, PAYMENT_AMT, paymentAmount);
    }

    private void runSchedule() {
      balance = cents(principal);
      totalInterest = cents(BigDecimal.ZERO);
      int lastPeriod = numberOfPayments;
      for (int period = 1; period <= lastPeriod && balance.signum() != 0; period++) {
        onePeriod(period);
      }
      writeMoney(parms, TOTAL_INTEREST, totalInterest);
      if ("B".equals(periodType)) {
        writeMoney(parms, BALLOON_AMT, periodPayment);
      }
      writeMoney(parms, FINAL_PAYMENT_AMT, periodPayment);
    }

    private void scheduleLine() {
      if (requestedPeriod > numberOfPayments) {
        setReturnCode(12);
        return;
      }
      balance = cents(principal);
      totalInterest = cents(BigDecimal.ZERO);
      BigDecimal beginningBalance = cents(BigDecimal.ZERO);
      for (int period = 1; period <= requestedPeriod; period++) {
        beginningBalance = balance;
        onePeriod(period);
      }
      CobolRuntime.writeAlpha(parms, LINE_TYPE, 1, periodType);
      writeMoney(parms, LINE_BEGIN_BAL, beginningBalance);
      writeMoney(parms, LINE_PAYMENT, periodPayment);
      writeMoney(parms, LINE_INTEREST, interest);
      writeMoney(parms, LINE_PRINCIPAL, principalPortion);
      writeMoney(parms, LINE_END_BAL, balance);
      writeMoney(parms, TOTAL_INTEREST, totalInterest);
    }

    private void onePeriod(int period) {
      interest = fixed(balance.multiply(periodicRate), 15, 2, true, true);
      if (balance.signum() == 0) {
        interest = cents(BigDecimal.ZERO);
        principalPortion = cents(BigDecimal.ZERO);
        periodPayment = cents(BigDecimal.ZERO);
        periodType = "F";
      } else if (period <= interestOnlyPeriods) {
        periodType = "I";
        periodPayment = interest;
        principalPortion = cents(BigDecimal.ZERO);
      } else if (period == numberOfPayments) {
        periodType = balloon ? "B" : "F";
        principalPortion = balance;
        periodPayment = cents(balance.add(interest));
      } else if (paymentAmount.subtract(interest).compareTo(balance) >= 0) {
        periodType = "F";
        principalPortion = balance;
        periodPayment = cents(balance.add(interest));
      } else {
        periodType = "A";
        periodPayment = paymentAmount;
        principalPortion = cents(paymentAmount.subtract(interest));
      }
      balance = cents(balance.subtract(principalPortion));
      totalInterest = cents(totalInterest.add(interest));
    }

    private void maximumPrincipal() {
      BigDecimal rawMaximum;
      if (periodicRate.signum() == 0) {
        rawMaximum = fixed(
            paymentAmount.multiply(BigDecimal.valueOf(numberOfAmortizationPayments)),
            21, 8, true, false);
      } else {
        BigDecimal factor = computeFactor();
        BigDecimal numerator = paymentAmount.multiply(factor.subtract(BigDecimal.ONE));
        BigDecimal denominator = periodicRate.multiply(factor);
        rawMaximum = fixed(CobolRuntime.decimalDivide(numerator, denominator), 21, 8, true, false);
      }
      BigDecimal maximum = fixed(rawMaximum, 15, 2, true, false);
      writeMoney(parms, MAX_PRINCIPAL, maximum);
    }

    private BigDecimal computeFactor() {
      BigDecimal onePlusRate = fixed(BigDecimal.ONE.add(periodicRate), 18, 15, false, false);
      BigDecimal factor = fixed(BigDecimal.ONE, 22, 15, false, false);
      for (int period = 1; period <= numberOfAmortizationPayments; period++) {
        factor = fixed(factor.multiply(onePlusRate), 22, 15, false, true);
      }
      return factor;
    }

    private void initializeOutput() {
      setReturnCode(0);
      writeComp3(parms, PERIODIC_RATE, 9, 16, 15, false, BigDecimal.ZERO, false);
      writeUnsignedDisplay(parms, NUM_PAYMENTS, 3, 0);
      writeUnsignedDisplay(parms, NUM_AMORT_PAYMENTS, 3, 0);
      writeMoney(parms, IO_PAYMENT_AMT, BigDecimal.ZERO);
      writeMoney(parms, FINAL_PAYMENT_AMT, BigDecimal.ZERO);
      writeMoney(parms, BALLOON_AMT, BigDecimal.ZERO);
      writeMoney(parms, TOTAL_INTEREST, BigDecimal.ZERO);
      writeMoney(parms, MAX_PRINCIPAL, BigDecimal.ZERO);
      writeMoney(parms, LINE_BEGIN_BAL, BigDecimal.ZERO);
      writeMoney(parms, LINE_PAYMENT, BigDecimal.ZERO);
      writeMoney(parms, LINE_INTEREST, BigDecimal.ZERO);
      writeMoney(parms, LINE_PRINCIPAL, BigDecimal.ZERO);
      writeMoney(parms, LINE_END_BAL, BigDecimal.ZERO);
      CobolRuntime.writeAlpha(parms, LINE_TYPE, 1, " ");
    }

    private void setReturnCode(int code) {
      returnCode = code;
      writeUnsignedDisplay(parms, RETURN_CODE, 2, code);
    }

    private boolean isPaymentCalculation() {
      return "PMT ".equals(function);
    }

    private boolean isLineCalculation() {
      return "LINE".equals(function);
    }

    private boolean isMaximumPrincipalCalculation() {
      return "MAXP".equals(function);
    }

    private boolean isMonthly() {
      return "M".equals(paymentFrequency);
    }

    private boolean isQuarterly() {
      return "Q".equals(paymentFrequency);
    }

    private static int divideForInteger(BigDecimal dividend, int divisor) {
      return fitInteger(CobolRuntime.decimalDivide(dividend, BigDecimal.valueOf(divisor)).intValue());
    }

    private static int fitInteger(int value) {
      return Math.floorMod(value, 1000);
    }

    private static int readUnsignedDisplay(byte[] memory, int offset, int digits) {
      return CobolRuntime.readDisplayDecimal(memory, offset, digits, 0, false, false, false).intValue();
    }

    private static void writeUnsignedDisplay(byte[] memory, int offset, int digits, int value) {
      CobolRuntime.writeDisplayDecimal(memory, offset, digits, 0, false, false, false,
          BigDecimal.valueOf(value), false);
    }

    private static BigDecimal readMoney(byte[] memory, int offset) {
      return CobolRuntime.readComp3(memory, offset, 8, 15, 2, true);
    }

    private static void writeMoney(byte[] memory, int offset, BigDecimal value) {
      writeComp3(memory, offset, 8, 15, 2, true, value, false);
    }

    private static void writeComp3(byte[] memory, int offset, int byteLength, int digits, int scale,
        boolean signed, BigDecimal value, boolean rounded) {
      CobolRuntime.writeComp3(memory, offset, byteLength, digits, scale, signed, value, rounded);
    }

    private static BigDecimal cents(BigDecimal value) {
      return fixed(value, 15, 2, true, false);
    }

    /**
     * Assigns a decimal to a COBOL fixed-point item.  Assignment first rounds or truncates at
     * the item scale and then keeps only the decimal digits in the item's PICTURE, exactly as
     * packed-decimal storage does when an intermediate value is too large.
     */
    private static BigDecimal fixed(BigDecimal value, int digits, int scale, boolean signed, boolean rounded) {
      if (value == null) value = BigDecimal.ZERO;
      boolean negative = signed && value.signum() < 0;
      BigDecimal scaled = value.abs().setScale(scale, rounded ? RoundingMode.HALF_UP : RoundingMode.DOWN);
      BigInteger units = scaled.movePointRight(scale).toBigInteger().mod(BigInteger.TEN.pow(digits));
      BigDecimal result = new BigDecimal(units).movePointLeft(scale);
      if (result.signum() == 0) return BigDecimal.ZERO.movePointLeft(scale);
      return negative ? result.negate() : result;
    }
  }
}
