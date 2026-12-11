import java.math.BigDecimal;
import java.math.RoundingMode;

/**
 * Java implementation of the AMLRULES monitoring engine.  The program keeps the
 * COBOL record layout for the linkage area, but expresses the rule logic with
 * ordinary structured Java control flow.
 */
public class CandidateProgram implements ProgramContract {
  private static final int PARMS_LENGTH = 17049;

  private static final int AMP_BUSINESS_DATE = 0;
  private static final int AMP_SEGMENT = 19;
  private static final int AMP_PEP_FLAG = 21;
  private static final int AMP_MSB_FLAG = 22;
  private static final int AMP_ANNUAL_INCOME = 24;
  private static final int AMP_ACCT_COUNT = 40;
  private static final int AMP_ACCT = 42;
  private static final int ACCT_STRIDE = 37;
  private static final int AMP_ITEM_COUNT = 782;
  private static final int AMP_ITEM = 785;
  private static final int ITEM_STRIDE = 56;
  private static final int AMP_HIT_COUNT = 14785;
  private static final int AMP_HIT = 14787;
  private static final int HIT_STRIDE = 113;
  private static final int AMP_RETURN_CODE = 17047;

  private static final int ACCT_NUMBER = 0;
  private static final int ACCT_DORMANT_DATE = 21;

  private static final int ITEM_DATE = 0;
  private static final int ITEM_ACCT = 8;
  private static final int ITEM_CODE = 20;
  private static final int ITEM_DR_CR = 24;
  private static final int ITEM_AMOUNT = 25;
  private static final int ITEM_CHANNEL = 33;
  private static final int ITEM_CP_ACCT = 37;
  private static final int ITEM_CP_COUNTRY = 54;

  private static final BigDecimal ZERO = BigDecimal.ZERO;
  private static final String AMOUNT_EDIT_PICTURE = "ZZZ,ZZZ,ZZ9.99";

  private static final String[] MONITORED_CODES = {
      "DCSH", "DCHK", "DACH", "DWIR", "DXFR", "WCSH",
      "WATM", "WCHK", "WACH", "WWIR", "WXFR", "WPOS"
  };

  private static final String[][] HIGH_RISK_COUNTRIES = {
      {"IR", "B"}, {"KP", "B"}, {"MM", "B"}, {"SY", "B"},
      {"CU", "B"}, {"HT", "G"}, {"NG", "G"}, {"VN", "G"},
      {"YE", "G"}, {"VE", "G"}, {"ZA", "G"}, {"KE", "G"},
      {"LB", "G"}, {"SS", "G"}, {"MZ", "G"}, {"CM", "G"}
  };

  private static final Scenario[] SCENARIOS = {
      new Scenario("AML1", "AMLRAPID", 3, "25000.00", 90, "**", 'H'),
      new Scenario("AML2", "AMLHRGEO", 0, "3000.00", 0, "**", 'H'),
      new Scenario("AML3", "AMLPEPLG", 0, "50000.00", 0, "**", 'H'),
      new Scenario("AML4", "AMLMSBSP", 30, "0.00", 300, "CBIN", 'M'),
      new Scenario("AML5", "AMLDORMR", 30, "5000.00", 0, "**", 'M'),
      new Scenario("AML6", "AMLRNDWR", 30, "100000.00", 0, "**", 'H'),
      new Scenario("AML7", "AMLPROFL", 30, "0.00", 200, "RTMAPW", 'M')
  };

  @Override
  public void execute(ProgramContext ctx) {
    byte[] parms = ctx.arg(0, "AML-RULE-PARMS", PARMS_LENGTH);
    ctx.returnCode = 0;
    new Engine(ctx, parms).run();
  }

  private static final class Scenario {
    final String id;
    final String ruleId;
    final int lookbackDays;
    final BigDecimal amount;
    final int percent;
    final String[] segments;
    final char severity;

    Scenario(String id, String ruleId, int lookbackDays, String amount,
        int percent, String segmentText, char severity) {
      this.id = id;
      this.ruleId = ruleId;
      this.lookbackDays = lookbackDays;
      this.amount = new BigDecimal(amount);
      this.percent = percent;
      this.segments = new String[5];
      String padded = (segmentText + "          ").substring(0, 10);
      for (int i = 0; i < 5; i++) {
        this.segments[i] = padded.substring(i * 2, i * 2 + 2);
      }
      this.severity = severity;
    }
  }

  private static final class Hit {
    String scenario;
    String ruleId;
    char severity;
    String account = spaces(12);
    BigDecimal amount = ZERO;
    String description = spaces(80);
  }

  private static final class DateParms {
    final byte[] data = new byte[43];

    DateParms() {
      for (int i = 0; i < data.length; i++) data[i] = (byte) ' ';
      writeDisplay(data, 4, 8, ZERO);
      writeDisplay(data, 12, 8, ZERO);
      writeSignedDisplay(data, 20, 5, ZERO);
      writeDisplay(data, 25, 8, ZERO);
      writeSignedDisplay(data, 33, 7, ZERO);
      writeDisplay(data, 41, 2, ZERO);
    }

    void function(String function) {
      CobolRuntime.writeAlpha(data, 0, 4, function);
    }

    void date1(BigDecimal date) {
      writeDisplay(data, 4, 8, date);
    }

    void number(BigDecimal number) {
      writeSignedDisplay(data, 20, 5, number);
    }

    BigDecimal resultDate() {
      return CobolRuntime.readDisplayDecimal(data, 25, 8, 0, false, false, false);
    }

    char resultFlag() {
      return (char) (data[40] & 0xff);
    }
  }

  private static final class Engine {
    private final ProgramContext ctx;
    private final byte[] parms;
    private int hitCount;

    Engine(ProgramContext ctx, byte[] parms) {
      this.ctx = ctx;
      this.parms = parms;
    }

    void run() {
      initialise();
      if (returnCode() == 0) {
        aml1RapidMovement();
        aml2HighRiskGeography();
        aml3PepLargeTransaction();
        aml4MsbVolumeSpike();
        aml5DormantReactivation();
        aml6RoundWireNewBeneficiary();
        aml7ProfileMismatch();
        if (hitCount > 0) {
          writeDisplay(parms, AMP_RETURN_CODE, 2, BigDecimal.valueOf(4));
        }
      }
    }

    private void initialise() {
      hitCount = 0;
      writeDisplay(parms, AMP_HIT_COUNT, 2, ZERO);
      writeDisplay(parms, AMP_RETURN_CODE, 2, ZERO);
      if (itemCount() > 250 || accountCount() > 20) {
        writeDisplay(parms, AMP_RETURN_CODE, 2, BigDecimal.valueOf(12));
        return;
      }
      DateParms dateParms = new DateParms();
      dateParms.function("VALD");
      dateParms.date1(businessDate());
      ctx.env.call("DATEUTIL", dateParms.data);
      if (dateParms.resultFlag() != 'Y') {
        writeDisplay(parms, AMP_RETURN_CODE, 2, BigDecimal.valueOf(12));
      }
    }

    private void aml1RapidMovement() {
      Scenario scenario = locateScenario("AML1");
      if (scenario == null) return;
      for (int creditIndex = 1; creditIndex <= itemCount(); creditIndex++) {
        if (itemDrCr(creditIndex) == 'C'
            && isMonitored(creditIndex)
            && itemAmount(creditIndex).compareTo(scenario.amount) >= 0) {
          checkAml1Credit(scenario, creditIndex);
        }
      }
    }

    private void checkAml1Credit(Scenario scenario, int creditIndex) {
      DateParms dateParms = new DateParms();
      dateParms.function("ADDD");
      dateParms.date1(itemDate(creditIndex));
      dateParms.number(BigDecimal.valueOf(scenario.lookbackDays));
      ctx.env.call("DATEUTIL", dateParms.data);
      BigDecimal windowEnd = dateParms.resultDate();
      if (windowEnd.compareTo(businessDate()) < 0) return;

      BigDecimal totalAll = ZERO;
      BigDecimal totalPrior = ZERO;
      for (int debitIndex = 1; debitIndex <= itemCount(); debitIndex++) {
        if (itemDrCr(debitIndex) == 'D'
            && isMonitored(debitIndex)
            && itemAccount(debitIndex).equals(itemAccount(creditIndex))
            && itemDate(debitIndex).compareTo(itemDate(creditIndex)) >= 0
            && itemDate(debitIndex).compareTo(windowEnd) <= 0) {
          totalAll = fixed15(totalAll.add(itemAmount(debitIndex)));
          if (itemDate(debitIndex).compareTo(businessDate()) < 0) {
            totalPrior = fixed15(totalPrior.add(itemAmount(debitIndex)));
          }
        }
      }

      BigDecimal limit = fixed17(scaledArithmetic(
          itemAmount(creditIndex).multiply(BigDecimal.valueOf(scenario.percent))
              .divide(BigDecimal.valueOf(100), 10, RoundingMode.DOWN), false));
      if (totalAll.compareTo(limit) >= 0 && totalPrior.compareTo(limit) < 0) {
        Hit hit = initHit(scenario);
        hit.account = itemAccount(creditIndex);
        hit.amount = totalAll;
        String creditAmount = editedAmount(itemAmount(creditIndex));
        String debitTotal = editedAmount(totalAll);
        hit.description = string80("RAPID MOVEMENT: CREDIT " + creditAmount
            + " ON " + numericText(itemDate(creditIndex), 8)
            + " OUT " + debitTotal);
        addHit(hit);
      }
    }

    private void aml2HighRiskGeography() {
      Scenario scenario = locateScenario("AML2");
      if (scenario == null) return;
      for (int item = 1; item <= itemCount(); item++) {
        boolean wire = itemChannel(item).equals("WIR")
            || itemCode(item).equals("DWIR")
            || itemCode(item).equals("WWIR");
        if (itemDate(item).compareTo(businessDate()) == 0
            && wire
            && itemAmount(item).compareTo(scenario.amount) >= 0) {
          for (String[] entry : HIGH_RISK_COUNTRIES) {
            if (entry[0].equals(itemCounterpartyCountry(item))) {
              raiseAml2Hit(scenario, item, entry[1]);
              break;
            }
          }
        }
      }
    }

    private void raiseAml2Hit(Scenario scenario, int item, String listLevel) {
      Hit hit = initHit(scenario);
      if ("G".equals(listLevel)) hit.severity = 'M';
      hit.account = itemAccount(item);
      hit.amount = itemAmount(item);
      hit.description = string80("HIGH-RISK GEOGRAPHY WIRE " + itemCode(item)
          + " COUNTRY " + itemCounterpartyCountry(item)
          + " LIST " + listLevel
          + " AMT " + editedAmount(itemAmount(item)));
      addHit(hit);
    }

    private void aml3PepLargeTransaction() {
      Scenario scenario = locateScenario("AML3");
      if (scenario == null || pepFlag() != 'Y') return;
      for (int item = 1; item <= itemCount(); item++) {
        if (itemDate(item).compareTo(businessDate()) == 0
            && isMonitored(item)
            && itemAmount(item).compareTo(scenario.amount) >= 0) {
          Hit hit = initHit(scenario);
          hit.account = itemAccount(item);
          hit.amount = itemAmount(item);
          hit.description = string80("PEP LARGE TRANSACTION " + itemCode(item)
              + " " + itemDrCr(item) + " AMT " + editedAmount(itemAmount(item)));
          addHit(hit);
        }
      }
    }

    private void aml4MsbVolumeSpike() {
      Scenario scenario = locateScenario("AML4");
      if (scenario == null || msbFlag() != 'Y') return;

      BigDecimal windowStart = addDays(businessDate(), -scenario.lookbackDays);
      BigDecimal totalToday = ZERO;
      BigDecimal totalPrior = ZERO;
      for (int item = 1; item <= itemCount(); item++) {
        if (!isMonitored(item)) continue;
        if (itemDate(item).compareTo(businessDate()) == 0) {
          totalToday = fixed15(totalToday.add(itemAmount(item)));
        } else if (itemDate(item).compareTo(windowStart) >= 0) {
          totalPrior = fixed15(totalPrior.add(itemAmount(item)));
        }
      }

      int businessDays = countBusinessDays(windowStart);
      if (businessDays <= 0 || totalPrior.compareTo(ZERO) <= 0) return;

      BigDecimal averageDaily = fixed15(CobolRuntime.decimalDivide(
          totalPrior, BigDecimal.valueOf(businessDays)), true);
      BigDecimal limit = fixed17(scaledArithmetic(averageDaily
          .multiply(BigDecimal.valueOf(scenario.percent))
          .divide(BigDecimal.valueOf(100), 10, RoundingMode.DOWN), false));
      if (totalToday.compareTo(limit) > 0) {
        Hit hit = initHit(scenario);
        hit.account = accountNumber(1);
        hit.amount = totalToday;
        hit.description = string80("MSB VOLUME SPIKE TODAY " + editedAmount(totalToday)
            + " VS 30D AVG " + editedAmount(averageDaily));
        addHit(hit);
      }
    }

    private int countBusinessDays(BigDecimal windowStart) {
      int count = 0;
      BigDecimal testDate = windowStart;
      while (testDate.compareTo(businessDate()) < 0) {
        DateParms businessDay = new DateParms();
        businessDay.function("ISBD");
        businessDay.date1(testDate);
        ctx.env.call("DATEUTIL", businessDay.data);
        if (businessDay.resultFlag() == 'Y') count++;
        testDate = addDays(testDate, 1);
      }
      return count;
    }

    private void aml5DormantReactivation() {
      Scenario scenario = locateScenario("AML5");
      if (scenario == null) return;
      BigDecimal windowStart = addDays(businessDate(), -scenario.lookbackDays);
      for (int account = 1; account <= accountCount(); account++) {
        if (accountDormantDate(account).compareTo(ZERO) > 0) {
          checkDormantAccount(scenario, account, windowStart);
        }
      }
    }

    private void checkDormantAccount(Scenario scenario, int account, BigDecimal windowStart) {
      BigDecimal reactivationDate = BigDecimal.valueOf(99999999L);
      BigDecimal totalAll = ZERO;
      boolean hasToday = false;
      for (int item = 1; item <= itemCount(); item++) {
        if (itemAccount(item).equals(accountNumber(account))
            && isMonitored(item)
            && itemDate(item).compareTo(accountDormantDate(account)) > 0) {
          if (itemDate(item).compareTo(reactivationDate) < 0) {
            reactivationDate = itemDate(item);
          }
          totalAll = fixed15(totalAll.add(itemAmount(item)));
          if (itemDate(item).compareTo(businessDate()) == 0) hasToday = true;
        }
      }
      if (hasToday
          && reactivationDate.compareTo(windowStart) >= 0
          && totalAll.compareTo(scenario.amount) > 0) {
        Hit hit = initHit(scenario);
        hit.account = accountNumber(account);
        hit.amount = totalAll;
        hit.description = string80("DORMANT SINCE " + numericText(accountDormantDate(account), 8)
            + " REACTIVATED " + numericText(reactivationDate, 8)
            + " ACTIVITY " + editedAmount(totalAll));
        addHit(hit);
      }
    }

    private void aml6RoundWireNewBeneficiary() {
      Scenario scenario = locateScenario("AML6");
      if (scenario == null) return;
      BigDecimal roundCents = BigDecimal.valueOf(1000L * 100L);
      for (int item = 1; item <= itemCount(); item++) {
        if (itemDate(item).compareTo(businessDate()) == 0
            && itemCode(item).equals("WWIR")
            && itemAmount(item).compareTo(scenario.amount) >= 0) {
          BigDecimal cents = unsignedInteger15(itemAmount(item).multiply(BigDecimal.valueOf(100)));
          if (CobolRuntime.fnMod(cents, roundCents).compareTo(ZERO) == 0) {
            checkAml6Beneficiary(scenario, item);
          }
        }
      }
    }

    private void checkAml6Beneficiary(Scenario scenario, int item) {
      boolean foundPriorBeneficiary = false;
      for (int prior = 1; prior <= itemCount() && !foundPriorBeneficiary; prior++) {
        if (prior != item
            && itemCounterpartyAccount(prior).equals(itemCounterpartyAccount(item))
            && itemDate(prior).compareTo(businessDate()) < 0) {
          foundPriorBeneficiary = true;
        }
      }
      if (!foundPriorBeneficiary) {
        Hit hit = initHit(scenario);
        hit.account = itemAccount(item);
        hit.amount = itemAmount(item);
        hit.description = string80("ROUND WIRE " + editedAmount(itemAmount(item))
            + " TO NEW BENEFICIARY " + itemCounterpartyAccount(item));
        addHit(hit);
      }
    }

    private void aml7ProfileMismatch() {
      Scenario scenario = locateScenario("AML7");
      if (scenario == null || annualIncome().compareTo(ZERO) <= 0) return;
      BigDecimal windowStart = addDays(businessDate(), 1 - scenario.lookbackDays);
      BigDecimal totalCredits = ZERO;
      boolean hasCreditToday = false;
      for (int item = 1; item <= itemCount(); item++) {
        if (itemDrCr(item) == 'C'
            && isMonitored(item)
            && itemDate(item).compareTo(windowStart) >= 0) {
          totalCredits = fixed15(totalCredits.add(itemAmount(item)));
          if (itemDate(item).compareTo(businessDate()) == 0) hasCreditToday = true;
        }
      }

      BigDecimal monthlyLimit = CobolRuntime.decimalDivide(
          CobolRuntime.decimalDivide(annualIncome(), BigDecimal.valueOf(12))
              .multiply(BigDecimal.valueOf(scenario.percent)),
          BigDecimal.valueOf(100));
      BigDecimal limit = fixed17(monthlyLimit, true);
      if (hasCreditToday && totalCredits.compareTo(limit) > 0) {
        Hit hit = initHit(scenario);
        hit.account = accountNumber(1);
        hit.amount = totalCredits;
        hit.description = string80("CREDITS 30D " + editedAmount(totalCredits)
            + " EXCEED PROFILE LIMIT " + editedAmount(limit));
        addHit(hit);
      }
    }

    private Scenario locateScenario(String wanted) {
      Scenario found = null;
      for (Scenario scenario : SCENARIOS) {
        if (scenario.id.equals(wanted)) found = scenario;
      }
      if (found == null) return null;
      String customerSegment = segment();
      for (String listed : found.segments) {
        if (listed.equals("**") || listed.equals(customerSegment)) return found;
      }
      return null;
    }

    private Hit initHit(Scenario scenario) {
      Hit hit = new Hit();
      hit.scenario = scenario.id;
      hit.ruleId = scenario.ruleId;
      hit.severity = scenario.severity;
      return hit;
    }

    private void addHit(Hit hit) {
      if (hitCount >= 20) return;
      hitCount++;
      writeDisplay(parms, AMP_HIT_COUNT, 2, BigDecimal.valueOf(hitCount));
      int base = AMP_HIT + (hitCount - 1) * HIT_STRIDE;
      CobolRuntime.writeAlpha(parms, base, 4, hit.scenario);
      CobolRuntime.writeAlpha(parms, base + 4, 8, hit.ruleId);
      CobolRuntime.writeAlpha(parms, base + 12, 1, String.valueOf(hit.severity));
      CobolRuntime.writeAlpha(parms, base + 13, 12, hit.account);
      writeComp3(parms, base + 25, 8, 15, hit.amount, false);
      CobolRuntime.writeAlpha(parms, base + 33, 80, hit.description);
    }

    private BigDecimal addDays(BigDecimal date, int days) {
      DateParms dateParms = new DateParms();
      dateParms.function("ADDD");
      dateParms.date1(date);
      dateParms.number(BigDecimal.valueOf(days));
      ctx.env.call("DATEUTIL", dateParms.data);
      return dateParms.resultDate();
    }

    private boolean isMonitored(int item) {
      String code = itemCode(item);
      for (String monitored : MONITORED_CODES) {
        if (monitored.equals(code)) return true;
      }
      return false;
    }

    private int itemCount() {
      return displayInt(parms, AMP_ITEM_COUNT, 3);
    }

    private int accountCount() {
      return displayInt(parms, AMP_ACCT_COUNT, 2);
    }

    private int returnCode() {
      return displayInt(parms, AMP_RETURN_CODE, 2);
    }

    private BigDecimal businessDate() {
      return CobolRuntime.readDisplayDecimal(parms, AMP_BUSINESS_DATE, 8, 0, false, false, false);
    }

    private String segment() {
      return CobolRuntime.readAlpha(parms, AMP_SEGMENT, 2);
    }

    private char pepFlag() {
      return (char) (parms[AMP_PEP_FLAG] & 0xff);
    }

    private char msbFlag() {
      return (char) (parms[AMP_MSB_FLAG] & 0xff);
    }

    private BigDecimal annualIncome() {
      return CobolRuntime.readComp3(parms, AMP_ANNUAL_INCOME, 8, 15, 2, true);
    }

    private int accountBase(int account) {
      return AMP_ACCT + (account - 1) * ACCT_STRIDE;
    }

    private String accountNumber(int account) {
      return CobolRuntime.readAlpha(parms, accountBase(account) + ACCT_NUMBER, 12);
    }

    private BigDecimal accountDormantDate(int account) {
      return CobolRuntime.readDisplayDecimal(parms,
          accountBase(account) + ACCT_DORMANT_DATE, 8, 0, false, false, false);
    }

    private int itemBase(int item) {
      return AMP_ITEM + (item - 1) * ITEM_STRIDE;
    }

    private BigDecimal itemDate(int item) {
      return CobolRuntime.readDisplayDecimal(parms, itemBase(item) + ITEM_DATE, 8, 0, false, false, false);
    }

    private String itemAccount(int item) {
      return CobolRuntime.readAlpha(parms, itemBase(item) + ITEM_ACCT, 12);
    }

    private String itemCode(int item) {
      return CobolRuntime.readAlpha(parms, itemBase(item) + ITEM_CODE, 4);
    }

    private char itemDrCr(int item) {
      return (char) (parms[itemBase(item) + ITEM_DR_CR] & 0xff);
    }

    private BigDecimal itemAmount(int item) {
      return CobolRuntime.readComp3(parms, itemBase(item) + ITEM_AMOUNT, 8, 15, 2, true);
    }

    private String itemChannel(int item) {
      return CobolRuntime.readAlpha(parms, itemBase(item) + ITEM_CHANNEL, 3);
    }

    private String itemCounterpartyAccount(int item) {
      return CobolRuntime.readAlpha(parms, itemBase(item) + ITEM_CP_ACCT, 17);
    }

    private String itemCounterpartyCountry(int item) {
      return CobolRuntime.readAlpha(parms, itemBase(item) + ITEM_CP_COUNTRY, 2);
    }
  }

  private static int displayInt(byte[] memory, int offset, int digits) {
    return CobolRuntime.readDisplayDecimal(memory, offset, digits, 0, false, false, false).intValue();
  }

  private static void writeDisplay(byte[] memory, int offset, int digits, BigDecimal value) {
    CobolRuntime.writeDisplayDecimal(memory, offset, digits, 0, false, false, false, value, false);
  }

  private static void writeSignedDisplay(byte[] memory, int offset, int digits, BigDecimal value) {
    CobolRuntime.writeDisplayDecimal(memory, offset, digits, 0, true, false, false, value, false);
  }

  private static void writeComp3(byte[] memory, int offset, int byteLen, int digits,
      BigDecimal value, boolean rounded) {
    CobolRuntime.writeComp3(memory, offset, byteLen, digits, 2, true, value, rounded);
  }

  private static BigDecimal fixed15(BigDecimal value) {
    return fixed15(value, false);
  }

  private static BigDecimal fixed15(BigDecimal value, boolean rounded) {
    byte[] packed = new byte[8];
    CobolRuntime.writeComp3(packed, 0, 8, 15, 2, true, value, rounded);
    return CobolRuntime.readComp3(packed, 0, 8, 15, 2, true);
  }

  private static BigDecimal fixed17(BigDecimal value) {
    return fixed17(value, false);
  }

  private static BigDecimal fixed17(BigDecimal value, boolean rounded) {
    byte[] packed = new byte[9];
    CobolRuntime.writeComp3(packed, 0, 9, 17, 2, true, value, rounded);
    return CobolRuntime.readComp3(packed, 0, 9, 17, 2, true);
  }

  private static BigDecimal scaledArithmetic(BigDecimal value, boolean rounded) {
    return value.setScale(2, rounded ? RoundingMode.HALF_UP : RoundingMode.DOWN);
  }

  private static BigDecimal unsignedInteger15(BigDecimal value) {
    return value.abs().setScale(0, RoundingMode.DOWN)
        .remainder(BigDecimal.TEN.pow(15));
  }

  private static String editedAmount(BigDecimal value) {
    byte[] edited = new byte[14];
    CobolRuntime.writeNumericEdited(edited, 0, AMOUNT_EDIT_PICTURE, value);
    return CobolRuntime.readAlpha(edited, 0, 14);
  }

  private static String numericText(BigDecimal value, int digits) {
    BigDecimal units = value.abs().setScale(0, RoundingMode.DOWN)
        .remainder(BigDecimal.TEN.pow(digits));
    String text = units.toBigInteger().toString();
    return "0".repeat(Math.max(0, digits - text.length())) + text;
  }

  private static String string80(String value) {
    return fixedLength(value, 80);
  }

  private static String fixedLength(String value, int length) {
    if (value.length() >= length) return value.substring(0, length);
    return value + spaces(length - value.length());
  }

  private static String spaces(int count) {
    return " ".repeat(Math.max(0, count));
  }
}
