#!/usr/bin/perl
# patch-domain-contract.pl LINKAGE-NAME DOMAIN-FILE < EquivalenceHarness.java > patched
# Adds an env-gated domain contract (DOMAIN_CONTRACT=1), applied after the recorded contract:
# for each field group in DOMAIN-FILE, with 30% probability per run, the group's bytes are
# replaced by a value drawn from the estate's reference data (catalogues, chart of accounts,
# 88-level value sets). Grouped fields move together, so upstream invariants (a transaction
# code and its debit/credit direction) are preserved.
# DOMAIN-FILE lines: "OFF:LEN[,OFF:LEN...]<TAB>valid|valid|...[<TAB>invalid|invalid|...]" where each
# value is the concatenation of the group's fields at their exact widths. The optional third column
# is the invalid class (values outside the domain, as upstream data errors would produce): when a
# group is replaced, 15% of draws come from it. '#' lines are comments.
use strict; use warnings;
my ($linkage, $domain) = @ARGV;
open my $df, '<', $domain or die "$domain: $!";
my (@groups);
while (<$df>) {
  chomp; next if /^#/ || !/\S/;
  my ($spec, $vals, $bad) = split /\t/, $_, 3;
  my @fields = map { [split /:/] } split /,/, $spec;
  my $width = 0; $width += $_->[1] for @fields;
  my @values = split /\|/, $vals, -1;
  my @invalid = defined $bad ? split(/\|/, $bad, -1) : ();
  for (@values, @invalid) { die "value '$_' is not $width bytes in group $spec" unless length($_) == $width; }
  push @groups, [\@fields, \@values, \@invalid];
}
die "no domain groups" unless @groups;
my $q = sub { my $s = shift; $s =~ s/\\/\\\\/g; $s =~ s/"/\\"/g; "\"$s\"" };
my $java = join(",\n      ", map {
  my ($f, $v, $b) = @$_;
  "new Object[] { new int[] {" . join(',', map { @$_ } @$f) . "}, new String[] {" . join(', ', map { $q->($_) } @$v) . "}, new String[] {" . join(', ', map { $q->($_) } @$b) . "} }"
} @groups);
local $/; my $src = <STDIN>;
$src =~ s{(    fuzzLinkage\(ctx, seed, validOnly\);\n(?:    if \(System\.getenv\("RECORDED_CONTRACT"\)[^\n]*\n)?)}{$1    if (System.getenv("DOMAIN_CONTRACT") != null) applyDomain(ctx, seed);\n} or die "anchor1";
$src =~ s{(  private static void fuzzLinkage\(ProgramContext ctx, long seed, boolean validOnly\) \{)}{  private static final Object[][] DOMAIN = {
      $java
  };

  private static void applyDomain(ProgramContext ctx, long seed) {
    byte[] buffer = ctx.linkage.get("$linkage");
    long x = HostEnv.mix(seed ^ 0xd0a1aL);
    for (Object[] group : DOMAIN) {
      x = HostEnv.mix(x);
      if (Math.floorMod(x, 100L) >= 30) continue;
      int[] f = (int[]) group[0];
      String[] values = (String[]) group[1];
      String[] invalid = (String[]) group[2];
      if (invalid.length > 0 && Math.floorMod(x >>> 40, 100L) < 15) values = invalid;
      byte[] v = values[(int) Math.floorMod(x >>> 8, (long) values.length)].getBytes(java.nio.charset.StandardCharsets.ISO_8859_1);
      int pos = 0;
      for (int i = 0; i < f.length; i += 2) { System.arraycopy(v, pos, buffer, f[i], f[i + 1]); pos += f[i + 1]; }
    }
  }

$1} or die "anchor2";
print $src;
