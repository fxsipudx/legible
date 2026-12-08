#!/usr/bin/perl
# patch-recorded-contract.pl LINKAGE-NAME RECORDS-FILE < EquivalenceHarness.java > patched
# Adds an env-gated upstream contract (RECORDED_CONTRACT=1): each run's linkage input is
# rebuilt from parameter blocks recorded at the module boundary during a real EOD run.
# Per run: pick one recorded block as the base; every linkage field inside the recorded
# prefix comes from the base with 70% probability, otherwise from another recorded block
# (field-wise recombination). Fields past the recorded prefix keep their fuzzed bytes.
# RECORDS-FILE: one block per line, "LGREC:<bytes>|" (printable DISPLAY data only).
use strict; use warnings;
my ($linkage, $records) = @ARGV;
open my $rf, '<', $records or die "$records: $!";
my @recs;
while (<$rf>) { next unless /^LGREC:(.*)\|\s*$/; push @recs, $1; }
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
    byte[] base = RECORDED[(int) Math.floorMod(x, (long) RECORDED.length)].getBytes(java.nio.charset.StandardCharsets.ISO_8859_1);
    for (int field = 0; field < F_LEN.length; field++) {
      if (!"$linkage".equals(F_ROOT[field]) || F_OFF[field] + F_LEN[field] > base.length) continue;
      x = HostEnv.mix(x);
      byte[] src = Math.floorMod(x, 100L) < 70 ? base
          : RECORDED[(int) Math.floorMod(x >>> 8, (long) RECORDED.length)].getBytes(java.nio.charset.StandardCharsets.ISO_8859_1);
      System.arraycopy(src, F_OFF[field], buffer, F_OFF[field], F_LEN[field]);
    }
  }

$1} or die "anchor2";
print $src;
