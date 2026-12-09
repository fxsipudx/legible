#!/usr/bin/perl
# mutgen.pl SRC.cbl OUTDIR -> OUTDIR/NNN.cbl + OUTDIR/index.tsv (id, line, operator, before, after)
use strict; use warnings;
my ($src, $out) = @ARGV;
open my $fh, '<', $src or die; my @L = <$fh>; close $fh;
mkdir $out;
open my $ix, '>', "$out/index.tsv" or die;
my $n = 0;
my $inproc = 0;
sub emit {
  my ($ln, $op, $new) = @_;
  my @M = @L; my $before = $M[$ln]; $M[$ln] = $new;
  return if $before eq $new;
  my $id = sprintf("%03d", ++$n);
  open my $o, '>', "$out/$id.cbl" or die; print $o @M; close $o;
  (my $b = $before) =~ s/\s+/ /g; (my $a = $new) =~ s/\s+/ /g;
  print $ix join("\t", $id, $ln + 1, $op, $b, $a), "\n";
}
for my $i (0 .. $#L) {
  my $l = $L[$i];
  next if length($l) > 6 && substr($l, 6, 1) eq '*';
  $inproc = 1 if $l =~ /PROCEDURE DIVISION/;
  # constants in WORKING-STORAGE VALUE clauses (numeric)
  if (!$inproc && $l =~ /VALUE\s+([0-9]+(?:\.[0-9]+)?)\./) {
    my $v = $1; my $nv = ($v =~ /\./) ? sprintf("%.2f", $v + 0.01) : $v + 1;
    (my $m = $l) =~ s/VALUE\s+\Q$v\E\./VALUE $nv./; emit($i, "CONST+", $m);
  }
  next unless $inproc;
  next if $l =~ /^\s{7}[0-9A-Z-]+\.\s*$/;          # paragraph headers
  # relational operator replacement on condition lines
  if ($l =~ /\b(IF|WHEN|UNTIL|AND|OR)\b/) {
    my %alt = ('>' => ['>=', '<', '='], '=' => ['NOT =', '>', '<']);
    while ($l =~ /(?<![<>=A-Z ]NOT )(?<=\s)(>|=)(?=\s)/g) {
      my ($op, $pos) = ($1, pos($l) - length($1));
      next if $op eq '=' && substr($l, 0, $pos) =~ /NOT\s+$/;
      for my $r (@{ $alt{$op} }) {
        my $m = $l; substr($m, $pos, length $op) = $r; emit($i, "ROR $op->$r", $m);
      }
    }
  }
  # numeric literal +1 in arithmetic/compare (not PIC, not level numbers)
  if ($l =~ /\b(MOVE|ADD|IF|COMPUTE|WHEN)\b/) {
    while ($l =~ /(?<=\s)(\d+)(?=\s|$)/g) {
      my ($v, $pos) = ($1, pos($l) - length($1));
      my $m = $l; substr($m, $pos, length $v) = sprintf("%0*d", length $v, $v + 1); emit($i, "LIT+1", $m);
    }
  }
  # Y/N flip in MOVE
  if ($l =~ /MOVE\s+'([YN])'/) {
    my $o = $1; my $f = $o eq 'Y' ? 'N' : 'Y'; (my $m = $l) =~ s/MOVE\s+'$o'/MOVE '$f'/; emit($i, "FLIP $o->$f", $m);
  }
  # statement deletion (single-line imperative)
  if ($l =~ /^(\s+)(MOVE|ADD|PERFORM\s+\d{4}-|SET)\b/ && $l !~ /PERFORM VARYING/) {
    my $ind = $1;
    # only delete if the statement ends on this line (next line starts a new verb/END/condition)
    my $next = $L[$i + 1] // '';
    next if $next =~ /^\s+(TO|ASSIGN)\b/ || $next =~ /^\s{20,}\S/ && $next !~ /^\s+(MOVE|ADD|PERFORM|IF|END-|ELSE|WHEN|SET|CALL|INITIALIZE|EVALUATE|GOBACK)\b/;
    emit($i, "DEL", "${ind}CONTINUE\n");
  }
}
close $ix;
print "$n mutants\n";
