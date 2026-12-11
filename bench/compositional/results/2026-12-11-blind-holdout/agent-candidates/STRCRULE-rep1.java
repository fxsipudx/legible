import java.math.BigDecimal;
import java.util.Arrays;

public class CandidateProgram implements ProgramContract {
  private static final int PARM_LENGTH = 6946;

  private static final int BUSINESS_DATE = 0;
  private static final int ITEM_COUNT = 18;
  private static final int ITEMS = 21;
  private static final int ITEM_STRIDE = 34;
  private static final int ITEM_DATE = 0;
  private static final int ITEM_DR_CR = 8;
  private static final int ITEM_AMOUNT = 9;
  private static final int ITEM_BRANCH = 17;

  private static final int PATTERN_COUNT = 6821;
  private static final int PATTERN_CODES = 6822;
  private static final int SCORE = 6830;
  private static final int SEVERITY = 6833;
  private static final int BAND_DAYS = 6834;
  private static final int ROLLING_CASH_IN = 6836;
  private static final int ROLLING_CASH_OUT = 6844;
  private static final int TODAY_BRANCHES = 6852;
  private static final int ROUND_COUNT = 6854;
  private static final int SUSPECT_AMOUNT = 6856;
  private static final int DESCRIPTION = 6864;
  private static final int RETURN_CODE = 6944;

  private static final BigDecimal CTR_THRESHOLD = new BigDecimal("10000.00");
  private static final BigDecimal S1_BAND_LOW = new BigDecimal("8000.00");
  private static final BigDecimal S1_BAND_HIGH = new BigDecimal("10000.00");
  private static final BigDecimal S3_ITEM_LOW = new BigDecimal("5000.00");
  private static final BigDecimal S4_ITEM_LOW = new BigDecimal("3000.00");

  @Override
  public void execute(ProgramContext ctx) {
    byte[] parms = ctx.arg(0, "STRC-RULE-PARMS", PARM_LENGTH);
    new StructuringRules(parms, ctx.env).execute();
    ctx.returnCode = 0;
  }

  private static final class StructuringRules {
    private final byte[] parms;
    private final HostEnv env;
    private final int businessDate;
    private final int itemCount;

    private int returnCode;
    private int patternCount;
    private int score;
    private int bandDays;
    private int todayBranches;
    private int roundCount;
    private BigDecimal rollingCashIn = BigDecimal.ZERO;
    private BigDecimal rollingCashOut = BigDecimal.ZERO;
    private BigDecimal suspectAmount = BigDecimal.ZERO;
    private final StringBuilder patternCodes = new StringBuilder("        ");

    private boolean todayActivity;
    private int dayCount;
    private final int[] dayDates = new int[200];
    private final BigDecimal[] dayCashIn = new BigDecimal[200];
    private final BigDecimal[] dayCashOut = new BigDecimal[200];
    private final boolean[] dayBandFlag = new boolean[200];

    private int s1StartDate;
    private int s2StartDate;
    private int s4StartDate;

    StructuringRules(byte[] parms, HostEnv env) {
      this.parms = parms;
      this.env = env;
      this.businessDate = displayInt(parms, BUSINESS_DATE, 8);
      this.itemCount = displayInt(parms, ITEM_COUNT, 3);
    }

    void execute() {
      initialiseOutput();
      if (itemCount > 200) {
        setReturnCode(12);
        writeAlpha("ITEM TABLE OVERFLOW");
      } else {
        if (!validBusinessDate()) {
          setReturnCode(12);
          writeAlpha("INVALID BUSINESS DATE");
        }
      }

      if (returnCode == 0) {
        calculateWindowStarts();
        buildDayTable();
      }
      if (returnCode == 0 && todayActivity) {
        checkS1Band();
        checkS2Rolling();
        checkS3Branches();
        checkS4Round();
        scoreAndDescribe();
      }
      writeOutputFields();
    }

    private void initialiseOutput() {
      returnCode = 0;
      patternCount = 0;
      score = 0;
      bandDays = 0;
      todayBranches = 0;
      roundCount = 0;
      rollingCashIn = BigDecimal.ZERO;
      rollingCashOut = BigDecimal.ZERO;
      suspectAmount = BigDecimal.ZERO;
      patternCodes.replace(0, 8, "        ");
      CobolRuntime.writeAlpha(parms, DESCRIPTION, 80, "");
      todayActivity = false;
      dayCount = 0;
    }

    private boolean validBusinessDate() {
      byte[] dateParms = dateParms("VALD", businessDate, 0);
      env.call("DATEUTIL", dateParms);
      return "Y".equals(CobolRuntime.readAlpha(dateParms, 40, 1));
    }

    private void calculateWindowStarts() {
      s1StartDate = addDays(businessDate, 1 - 10);
      s2StartDate = addBusinessDays(businessDate, 1 - 5);
      s4StartDate = addDays(businessDate, 1 - 7);
    }

    private int addDays(int date, int number) {
      byte[] dateParms = dateParms("ADDD", date, number);
      env.call("DATEUTIL", dateParms);
      return displayInt(dateParms, 25, 8);
    }

    private int addBusinessDays(int date, int number) {
      byte[] dateParms = dateParms("ADDB", date, number);
      env.call("DATEUTIL", dateParms);
      return displayInt(dateParms, 25, 8);
    }

    private static byte[] dateParms(String function, int date, int number) {
      byte[] value = new byte[43];
      Arrays.fill(value, (byte) ' ');
      CobolRuntime.writeAlpha(value, 0, 4, function);
      writeDisplay(value, 4, 8, false, date);
      writeDisplay(value, 12, 8, false, 0);
      writeDisplay(value, 20, 5, true, number);
      writeDisplay(value, 25, 8, false, 0);
      writeDisplay(value, 33, 7, true, 0);
      writeDisplay(value, 41, 2, false, 0);
      return value;
    }

    private void buildDayTable() {
      for (int item = 0; item < itemCount; item++) {
        int base = itemBase(item);
        int date = displayInt(parms, base + ITEM_DATE, 8);
        if (date == businessDate) todayActivity = true;

        int day = findDay(date);
        if (day < 0) {
          day = dayCount++;
          dayDates[day] = date;
          dayCashIn[day] = BigDecimal.ZERO;
          dayCashOut[day] = BigDecimal.ZERO;
          dayBandFlag[day] = false;
        }

        BigDecimal amount = itemAmount(item);
        if (itemDrCr(item) == 'C') {
          dayCashIn[day] = packed15(dayCashIn[day].add(amount));
        } else {
          dayCashOut[day] = packed15(dayCashOut[day].add(amount));
        }
      }
    }

    private void checkS1Band() {
      for (int item = 0; item < itemCount; item++) {
        int base = itemBase(item);
        int date = displayInt(parms, base + ITEM_DATE, 8);
        BigDecimal amount = itemAmount(item);
        if (itemDrCr(item) == 'C'
            && date >= s1StartDate
            && date <= businessDate
            && amount.compareTo(S1_BAND_LOW) >= 0
            && amount.compareTo(S1_BAND_HIGH) <= 0) {
          suspectAmount = packed15(suspectAmount.add(amount));
          int day = findDay(date);
          if (day >= 0 && !dayBandFlag[day]) {
            dayBandFlag[day] = true;
            bandDays = (bandDays + 1) % 100;
          }
        }
      }
      if (bandDays >= 2) addPattern("S1");
    }

    private void checkS2Rolling() {
      BigDecimal maxDayIn = BigDecimal.ZERO;
      BigDecimal maxDayOut = BigDecimal.ZERO;
      for (int day = 0; day < dayCount; day++) {
        if (dayDates[day] >= s2StartDate && dayDates[day] <= businessDate) {
          rollingCashIn = packed15(rollingCashIn.add(dayCashIn[day]));
          rollingCashOut = packed15(rollingCashOut.add(dayCashOut[day]));
          if (dayCashIn[day].compareTo(maxDayIn) > 0) maxDayIn = dayCashIn[day];
          if (dayCashOut[day].compareTo(maxDayOut) > 0) maxDayOut = dayCashOut[day];
        }
      }
      if ((rollingCashIn.compareTo(CTR_THRESHOLD) > 0 && maxDayIn.compareTo(CTR_THRESHOLD) <= 0)
          || (rollingCashOut.compareTo(CTR_THRESHOLD) > 0 && maxDayOut.compareTo(CTR_THRESHOLD) <= 0)) {
        addPattern("S2");
      }
    }

    private void checkS3Branches() {
      int qualifyingItems = 0;
      String[] branches = new String[50];
      int branchCount = 0;
      for (int item = 0; item < itemCount; item++) {
        int base = itemBase(item);
        int date = displayInt(parms, base + ITEM_DATE, 8);
        BigDecimal amount = itemAmount(item);
        if (date == businessDate
            && amount.compareTo(S3_ITEM_LOW) >= 0
            && amount.compareTo(CTR_THRESHOLD) <= 0) {
          qualifyingItems++;
          String branch = CobolRuntime.readAlpha(parms, base + ITEM_BRANCH, 5);
          boolean found = false;
          for (int i = 0; i < branchCount; i++) {
            if (branches[i].equals(branch)) {
              found = true;
              break;
            }
          }
          if (!found && branchCount < branches.length) {
            branches[branchCount++] = branch;
          }
        }
      }
      todayBranches = branchCount;
      if (qualifyingItems >= 2 && branchCount >= 2) addPattern("S3");
    }

    private void checkS4Round() {
      for (int item = 0; item < itemCount; item++) {
        int base = itemBase(item);
        int date = displayInt(parms, base + ITEM_DATE, 8);
        BigDecimal amount = itemAmount(item);
        if (itemDrCr(item) == 'C'
            && date >= s4StartDate
            && date <= businessDate
            && amount.compareTo(S4_ITEM_LOW) >= 0) {
          BigDecimal cents = unsignedDisplay15(amount.multiply(BigDecimal.valueOf(100)));
          if (CobolRuntime.fnMod(cents, BigDecimal.valueOf(10000)).signum() == 0) {
            roundCount = (roundCount + 1) % 100;
          }
        }
      }
      if (roundCount >= 3) addPattern("S4");
    }

    private void scoreAndDescribe() {
      int scoreWork = 0;
      for (int i = 0; i < patternCount; i++) {
        String pattern = patternCodes.substring(i * 2, i * 2 + 2);
        if ("S1".equals(pattern)) scoreWork += 40;
        else if ("S2".equals(pattern)) scoreWork += 30;
        else if ("S3".equals(pattern)) scoreWork += 25;
        else if ("S4".equals(pattern)) scoreWork += 15;
      }
      score = Math.min(scoreWork, 100);

      if (patternCount > 0) {
        setReturnCode(4);
        if (suspectAmount.signum() == 0) suspectAmount = rollingCashIn;
      }
    }

    private void addPattern(String code) {
      if (patternCount < 4) {
        patternCodes.replace(patternCount * 2, patternCount * 2 + 2, code);
      }
      patternCount++;
    }

    private void writeOutputFields() {
      writeDisplay(parms, PATTERN_COUNT, 1, false, patternCount);
      CobolRuntime.writeAlpha(parms, PATTERN_CODES, 8, patternCodes.toString());
      writeDisplay(parms, SCORE, 3, false, score);
      CobolRuntime.writeAlpha(parms, SEVERITY, 1, severity());
      writeDisplay(parms, BAND_DAYS, 2, false, bandDays);
      writePacked(parms, ROLLING_CASH_IN, rollingCashIn);
      writePacked(parms, ROLLING_CASH_OUT, rollingCashOut);
      writeDisplay(parms, TODAY_BRANCHES, 2, false, todayBranches);
      writeDisplay(parms, ROUND_COUNT, 2, false, roundCount);
      writePacked(parms, SUSPECT_AMOUNT, suspectAmount);
      if (patternCount > 0) writeDescription();
      writeDisplay(parms, RETURN_CODE, 2, false, returnCode);
    }

    private String severity() {
      if (score >= 60) return "H";
      if (score >= 30) return "M";
      return "L";
    }

    private void writeDescription() {
      if (patternCount == 0) {
        CobolRuntime.writeAlpha(parms, DESCRIPTION, 80, "");
        return;
      }
      byte[] editedAmount = new byte[12];
      CobolRuntime.writeNumericEdited(editedAmount, 0, "Z,ZZZ,ZZ9.99", suspectAmount);
      String text = "POSSIBLE STRUCTURING PATTERNS "
          + patternCodes
          + " SCORE "
          + decimalText(score, 3)
          + " AMT "
          + CobolRuntime.readAlpha(editedAmount, 0, editedAmount.length);
      CobolRuntime.writeAlpha(parms, DESCRIPTION, 80, text);
    }

    private void writeAlpha(String text) {
      CobolRuntime.writeAlpha(parms, DESCRIPTION, 80, text);
    }

    private void setReturnCode(int value) {
      returnCode = value;
    }

    private int findDay(int date) {
      for (int i = 0; i < dayCount; i++) {
        if (dayDates[i] == date) return i;
      }
      return -1;
    }

    private int itemBase(int item) {
      return ITEMS + item * ITEM_STRIDE;
    }

    private char itemDrCr(int item) {
      int b = CobolRuntime.byteAt(parms, itemBase(item) + ITEM_DR_CR) & 0xff;
      return (char) b;
    }

    private BigDecimal itemAmount(int item) {
      return CobolRuntime.readComp3(parms, itemBase(item) + ITEM_AMOUNT, 8, 15, 2, true);
    }
  }

  private static int displayInt(byte[] memory, int off, int digits) {
    return CobolRuntime.readDisplayDecimal(memory, off, digits, 0, false, false, false).intValue();
  }

  private static void writeDisplay(byte[] memory, int off, int digits, boolean signed, int value) {
    CobolRuntime.writeDisplayDecimal(memory, off, digits, 0, signed, false, false,
        BigDecimal.valueOf(value), false);
  }

  private static void writePacked(byte[] memory, int off, BigDecimal value) {
    CobolRuntime.writeComp3(memory, off, 8, 15, 2, true, value, false);
  }

  private static BigDecimal packed15(BigDecimal value) {
    byte[] temp = new byte[8];
    writePacked(temp, 0, value);
    return CobolRuntime.readComp3(temp, 0, 8, 15, 2, true);
  }

  private static BigDecimal unsignedDisplay15(BigDecimal value) {
    byte[] temp = new byte[15];
    CobolRuntime.writeDisplayDecimal(temp, 0, 15, 0, false, false, false, value, false);
    return CobolRuntime.readDisplayDecimal(temp, 0, 15, 0, false, false, false);
  }

  private static String decimalText(int value, int digits) {
    String text = Integer.toString(Math.floorMod(value, pow10(digits)));
    while (text.length() < digits) text = "0" + text;
    return text;
  }

  private static int pow10(int digits) {
    int result = 1;
    for (int i = 0; i < digits; i++) result *= 10;
    return result;
  }
}
