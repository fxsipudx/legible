#!/usr/bin/perl
# patch-boundary-contract.pl LINKAGE-NAME < EquivalenceHarness.java > patched
# Adds an env-gated boundary contract (BOUNDARY_CONTRACT=1), applied after the other contracts.
# In half the runs the oracle (Stage0Program) is executed once on the prepared input with
# CobolRuntime.CMPLOG switched on, recording the operands of every numeric comparison it
# evaluates, including limits it computes. One numeric linkage field is then set to a recorded
# operand, exactly or one unit (at the field's scale) either side. This places inputs on the
# boundaries the program really tests (comparison-operand feedback, as in cmplog fuzzing).
use strict; use warnings;
my ($linkage) = @ARGV;
local $/; my $src = <STDIN>;
$src =~ s{(    fuzzLinkage\(ctx, seed, validOnly\);\n(?:    if \(System\.getenv\("(?:RECORDED|DOMAIN)_CONTRACT"\)[^\n]*\n)*)}{$1    if (System.getenv("BOUNDARY_CONTRACT") != null) applyBoundary(ctx, seed);\n} or die "anchor1";
$src =~ s{(  private static void fuzzLinkage\(ProgramContext ctx, long seed, boolean validOnly\) \{)}{  private static void applyBoundary(ProgramContext ctx, long seed) {
    long x = HostEnv.mix(seed ^ 0xb0d4L);
    if (Math.floorMod(x, 100L) >= 50) return;
    ProgramContext probe = probeContext(ctx);
    java.util.List<BigDecimal> log = new java.util.ArrayList<>();
    CobolRuntime.CMPLOG = log;
    try { new Stage0Program().execute(probe); } catch (Throwable ignored) { }
    finally { CobolRuntime.CMPLOG = null; }
    if (log.isEmpty()) return;
    java.util.List<Integer> numeric = new java.util.ArrayList<>();
    for (int field = 0; field < F_LEN.length; field++) {
      if ("$linkage".equals(F_ROOT[field]) && F_USAGE[field] != 3 && F_USAGE[field] != 4) numeric.add(field);
    }
    if (numeric.isEmpty()) return;
    byte[] buffer = ctx.linkage.get("$linkage");
    x = HostEnv.mix(x);
    int field = numeric.get((int) Math.floorMod(x, (long) numeric.size()));
    x = HostEnv.mix(x);
    BigDecimal value = log.get((int) Math.floorMod(x, (long) log.size()));
    x = HostEnv.mix(x);
    int step = (int) Math.floorMod(x, 4L) - 1; // -1, 0, 0, +1 units
    if (step == 2) step = 0;
    BigDecimal unit = BigDecimal.ONE.movePointLeft(Math.max(0, F_SCALE[field]));
    writeNumeric(buffer, field, value.add(unit.multiply(BigDecimal.valueOf(step))));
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
