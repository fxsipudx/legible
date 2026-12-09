#!/usr/bin/perl
# patch-recorded-contract.pl LINKAGE-NAME RECORDS-FILE < EquivalenceHarness.java > patched
# Adds an env-gated upstream contract (RECORDED_CONTRACT=1): each run's linkage input is
# rebuilt from parameter blocks recorded at the module boundary during a real EOD run.
# Per run: pick one recorded block as the base; every occurrence of every linkage field inside
# the recorded prefix (OCCURS tables included) comes from the base with 70% probability,
# otherwise from any occurrence of another recorded block (field- and occurrence-wise
# recombination). Scalar DISPLAY/COMP-3 numbers are nudged by -1..+3 units with 15%
# probability, so recorded counts, dates and amounts reach their neighbours. Fields past the
# recorded prefix keep their fuzzed bytes.
# RECORDS-FILE: one block per line, "LGREC:<hex>|" (FUNCTION HEX-OF of the linkage prefix).
use strict; use warnings;
my ($linkage, $records) = @ARGV;
open my $rf, '<', $records or die "$records: $!";
my @recs;
while (<$rf>) { next unless /^LGREC:([0-9A-Fa-f]+)\|\s*$/; push @recs, uc $1; }
die "no records" unless @recs;
my %seen; @recs = grep { !$seen{$_}++ } @recs;
my $javarecs = join(",\n      ", map { my $s = $_; $s =~ s/\\/\\\\/g; $s =~ s/"/\\"/g; "\"$s\"" } @recs);
local $/; my $src = <STDIN>;
$src =~ s{(    fuzzLinkage\(ctx, seed, validOnly\);\n)}{$1    if (System.getenv("RECORDED_CONTRACT") != null) applyRecorded(ctx, seed);\n} or die "anchor1";
$src =~ s{(  private static void fuzzLinkage\(ProgramContext ctx, long seed, boolean validOnly\) \{)}{  private static final String[] RECORDED = {
      $javarecs
  };

  private static void applyRecorded(ProgramContext ctx, long seed) {
    byte[] buffer = ctx.linkage.get("$linkage");
    long x = HostEnv.mix(seed ^ 0x7ec0bdL);
    byte[] base = CobolRuntime.bytesFromHex(RECORDED[(int) Math.floorMod(x, (long) RECORDED.length)]);
    for (int field = 0; field < F_LEN.length; field++) {
      if (!"$linkage".equals(F_ROOT[field])) continue;
      int outer = Math.max(1, F_OUTER_OCCURS[field]);
      int inner = Math.max(1, F_OCCURS[field]);
      int outerStride = Math.max(1, F_OUTER_STRIDE[field]);
      int innerStride = Math.max(1, F_STRIDE[field]);
      for (int o = 0; o < outer; o++) {
        for (int i = 0; i < inner; i++) {
          int off = F_OFF[field] + o * outerStride + i * innerStride;
          if (off + F_LEN[field] > base.length) continue;
          // each occurrence: from the base block, or from any occurrence of any recorded block
          x = HostEnv.mix(x);
          byte[] src = base;
          int from = off;
          if (Math.floorMod(x, 100L) >= 70) {
            src = CobolRuntime.bytesFromHex(RECORDED[(int) Math.floorMod(x >>> 8, (long) RECORDED.length)]);
            int so = (int) Math.floorMod(x >>> 24, (long) outer);
            int si = (int) Math.floorMod(x >>> 40, (long) inner);
            from = F_OFF[field] + so * outerStride + si * innerStride;
            if (from + F_LEN[field] > src.length) { src = base; from = off; }
          }
          System.arraycopy(src, from, buffer, off, F_LEN[field]);
        }
      }
      // neighbourhood: nudge a recorded scalar number (a count, a date, an amount) a few units
      if (outer == 1 && inner == 1 && (F_USAGE[field] == 0 || F_USAGE[field] == 1)
          && F_OFF[field] + F_LEN[field] <= base.length) {
        x = HostEnv.mix(x);
        if (Math.floorMod(x, 100L) < 15) {
          int off = F_OFF[field];
          BigDecimal value = F_USAGE[field] == 0
              ? CobolRuntime.readDisplayDecimal(buffer, off, F_DIGITS[field], F_SCALE[field], F_SIGNED[field], (F_SIGN_MODE[field] & 1) != 0, (F_SIGN_MODE[field] & 2) != 0)
              : CobolRuntime.readComp3(buffer, off, F_LEN[field], F_DIGITS[field], F_SCALE[field], F_SIGNED[field]);
          long step = new long[] {-1, 1, 2, 3}[(int) Math.floorMod(x >>> 8, 4L)];
          writeNumeric(buffer, field, value.add(BigDecimal.valueOf(step).movePointLeft(Math.max(0, F_SCALE[field]))));
        }
      }
    }
  }

$1} or die "anchor2";
print $src;
