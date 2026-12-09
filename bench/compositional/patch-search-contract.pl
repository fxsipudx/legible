#!/usr/bin/perl
# patch-search-contract.pl LINKAGE-NAME < EquivalenceHarness.java > patched
# Adds an env-gated search contract (SEARCH_CONTRACT=1), applied after the other contracts.
# Branch-distance search: in 5% of the runs, probe the oracle once with comparison
# logging, pick one comparison site it reached, and hill-climb on the scalar numeric linkage
# fields (steps of +-1, 10, ... 100000 units) to drive |a - b| at that site to zero. Each
# step is one oracle run; a step that leaves the site unreached counts as no improvement.
# This reaches boundaries that are functions of several inputs (an account age computed
# from two dates), which single-field operand feedback cannot.
use strict; use warnings;
my ($linkage) = @ARGV;
local $/; my $src = <STDIN>;
$src =~ s{(    fuzzLinkage\(ctx, seed, validOnly\);\n(?:    if \(System\.getenv\("[A-Z]+_CONTRACT"\)[^\n]*\n)*)}{$1    if (System.getenv("SEARCH_CONTRACT") != null) applySearch(ctx, seed);\n} or die "anchor1";
$src =~ s{(  private static void fuzzLinkage\(ProgramContext ctx, long seed, boolean validOnly\) \{)}{  /** Smallest |a - b| logged at comparison site, or null if the oracle never reached it. */
  private static BigDecimal siteDistance(ProgramContext input, int site, java.util.Set<Integer> reached) {
    ProgramContext probe = probeContext(input);
    java.util.List<BigDecimal> log = new java.util.ArrayList<>();
    java.util.List<Integer> sites = new java.util.ArrayList<>();
    CobolRuntime.CMPLOG = log;
    CobolRuntime.CMPSITES = sites;
    try { new Stage0Program().execute(probe); } catch (Throwable ignored) { }
    finally { CobolRuntime.CMPLOG = null; CobolRuntime.CMPSITES = null; }
    BigDecimal best = null;
    for (int k = 0; k < sites.size() \&\& 2 * k + 1 < log.size(); k++) {
      if (reached != null) reached.add(sites.get(k));
      if (sites.get(k) != site) continue;
      BigDecimal d = log.get(2 * k).subtract(log.get(2 * k + 1)).abs();
      if (best == null || d.compareTo(best) < 0) best = d;
    }
    return best;
  }

  private static BigDecimal readScalar(byte[] buffer, int field) {
    int off = F_OFF[field];
    return F_USAGE[field] == 0
        ? CobolRuntime.readDisplayDecimal(buffer, off, F_DIGITS[field], F_SCALE[field], F_SIGNED[field], (F_SIGN_MODE[field] & 1) != 0, (F_SIGN_MODE[field] & 2) != 0)
        : CobolRuntime.readComp3(buffer, off, F_LEN[field], F_DIGITS[field], F_SCALE[field], F_SIGNED[field]);
  }

  private static void applySearch(ProgramContext ctx, long seed) {
    long x = HostEnv.mix(seed ^ 0x5ea4c4L);
    if (Math.floorMod(x, 100L) >= 5) return;
    byte[] buffer = ctx.linkage.get("$linkage");
    java.util.Set<Integer> reached = new java.util.TreeSet<>();
    siteDistance(ctx, -1, reached);
    if (reached.isEmpty()) return;
    Integer[] siteList = reached.toArray(new Integer[0]);
    x = HostEnv.mix(x);
    int site = siteList[(int) Math.floorMod(x, (long) siteList.length)];
    java.util.List<Integer> fields = new java.util.ArrayList<>();
    for (int field = 0; field < F_LEN.length; field++) {
      if ("$linkage".equals(F_ROOT[field]) \&\& Math.max(1, F_OUTER_OCCURS[field]) == 1
          \&\& Math.max(1, F_OCCURS[field]) == 1 \&\& (F_USAGE[field] == 0 || F_USAGE[field] == 1)) fields.add(field);
    }
    if (fields.isEmpty()) return;
    long[] magnitudes = {1, 10, 100, 1000, 10000, 100000};
    BigDecimal distance = siteDistance(ctx, site, null);
    if (distance == null) return;
    int evaluations = 0;
    while (distance.signum() != 0 \&\& evaluations < 200) {
      boolean improved = false;
      int tries = fields.size() * magnitudes.length * 2;
      for (int t = 0; t < tries \&\& evaluations < 200; t++) {
        x = HostEnv.mix(x);
        int field = fields.get((int) Math.floorMod(x, (long) fields.size()));
        long magnitude = magnitudes[(int) Math.floorMod(x >>> 8, (long) magnitudes.length)];
        long sign = ((x >>> 16) \& 1L) == 0 ? 1 : -1;
        BigDecimal unit = BigDecimal.ONE.movePointLeft(Math.max(0, F_SCALE[field]));
        byte[] saved = buffer.clone();
        writeNumeric(buffer, field, readScalar(buffer, field).add(unit.multiply(BigDecimal.valueOf(sign * magnitude))));
        evaluations++;
        BigDecimal next = siteDistance(ctx, site, null);
        if (next != null \&\& next.compareTo(distance) < 0) { distance = next; improved = true; break; }
        System.arraycopy(saved, 0, buffer, 0, buffer.length);
      }
      if (!improved) break;
    }
  }

$1} or die "anchor2";
my $probe_helpers = <<'JAVA';
  /** Oracle run-unit state while a sequence runs (null otherwise); probes start from it. */
  static Map<String, byte[]> RUN_UNIT_STORAGE;
  static Map<String, Integer> RUN_UNIT_INDEXES;

  /** A probe copy of the prepared input that also carries the oracle's run-unit state. */
  static ProgramContext probeContext(ProgramContext ctx) {
    ProgramContext probe = copyInputContext(ctx);
    if (RUN_UNIT_STORAGE != null) {
      for (Map.Entry<String, byte[]> e : RUN_UNIT_STORAGE.entrySet()) probe.storage.put(e.getKey(), e.getValue().clone());
      probe.indexes.putAll(RUN_UNIT_INDEXES);
    }
    return probe;
  }

JAVA
$src =~ s{(  private static void fuzzLinkage\(ProgramContext ctx, long seed, boolean validOnly\) \{)}{$probe_helpers$1} or die "helpers" unless $src =~ /RUN_UNIT_STORAGE/;

print $src;
