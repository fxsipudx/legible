#!/usr/bin/perl
# paylimit-new-account-ach.pl > PAYLIMIT-new-account-ach.cases
# The 18 ACH payments of results/2026-12-11-agent-candidates/paylimit-native-probe.csv as
# PAY-LIMIT-PARMS (161 bytes, PLMPARM.cpy) for hybrid/replay.sh: segments CB/IN/RT, account
# opened 10 or 31 days before 2026-09-30, $2,500 / $2,501 / $3,000, account ACH limit $10,000,
# nothing used today. Output fields start as spaces / packed zero.
# Development fixture for the corporate new-account exception (PAYLIMIT.cbl 241-247), selected
# after inspecting the agents' code: not blind evidence.
use strict; use warnings;
sub comp3 { my ($cents) = @_; return pack 'H*', sprintf('%015d', $cents) . 'c' }   # S9(13)V99
for my $seg (qw(CB IN RT)) {
  for my $opened (qw(20260920 20260830)) {
    for my $usd (2500, 2501, 3000) {
      my $p = 'A' . comp3($usd * 100) . $seg . $opened . '20260930'
        . comp3(0) x 3 . comp3(1_000_000) . comp3(0)          # used today x3, ACH limit, wire limit
        . '  ' . ' ' . ' ' x 4 . ' ' x 50 . ' ' . ' ' . ' '    # bene country, decision, reason, text, flags
        . comp3(0) x 4 . '00';                                  # txn/daily/remaining/dual, return code
      die 'length ' . length($p) unless length($p) == 161;
      print "$seg-$opened-$usd\t", unpack('H*', $p), "\n";
    }
  }
}
