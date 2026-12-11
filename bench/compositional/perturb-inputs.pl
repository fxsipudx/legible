#!/usr/bin/perl
# perturb-inputs.pl CORPUS-ROOT OUT-DIR [SEED]
# Builds deterministic unseen input variants under OUT-DIR:
#   seed-day2/ input-day2/   (business date 2026-10-01)
#   seed-ye/   input-ye/     (business date 2026-12-31)
# Rows are derived generically from existing pipe-separated rows: valid accounts/types are rotated
# through values already present in the same column, dates move to the target business date, amounts
# are nudged or put on round boundaries, and keys/references are deterministically renumbered.
use strict; use warnings;
use File::Copy qw(copy);
use File::Path qw(make_path);

my ($root, $out, $seed) = @ARGV;
$seed = 99999 unless defined $seed;
die "usage: perturb-inputs.pl CORPUS-ROOT OUT-DIR [SEED]\n" unless defined $out;
make_path($out);

sub det {
  my ($row, $col, $salt, $mod) = @_;
  return ($seed + ($row + 1) * 37 + ($col + 1) * 101 + $salt * 1009) % $mod;
}

sub bump_token {
  my ($token, $salt) = @_;
  return $token unless $token =~ /^([A-Za-z-]*?)(\d{4,})$/;
  my ($prefix, $digits) = ($1, $2);
  my $width = length $digits;
  my $modulus = 10 ** $width;
  my $n = (int($digits) + 17000 + $salt * 733 + $seed) % $modulus;
  return $prefix . sprintf('%0*d', $width, $n);
}

sub read_psv {
  my ($path) = @_;
  open my $fh, '<', $path or die "$path: $!";
  my (@lines, @header);
  while (my $line = <$fh>) {
    chomp $line;
    push @lines, $line;
    if (!@header && $line =~ /^#\s*(.*\|.*)$/) { @header = map { uc } split /\|/, $1; }
  }
  close $fh;
  return (\@lines, \@header);
}

sub column_domains {
  my ($rows) = @_;
  my %dom;
  for my $r (@$rows) {
    for my $c (0 .. $#$r) {
      my $v = $r->[$c] // '';
      next unless length $v && length($v) <= 30;
      $dom{$c}{$v} = 1;
    }
  }
  return map { [sort keys %{ $dom{$_} // {} }] } 0 .. 50;
}

sub mutate_psv {
  my ($in, $outfile, $target_date, $salt, $rotate_types) = @_;
  $rotate_types = 1 unless defined $rotate_types;
  my ($lines, $header) = read_psv($in);
  my @rows;
  for my $line (@$lines) {
    next if $line =~ /^#/ || $line !~ /\S/;
    push @rows, [split /\|/, $line, -1];
  }
  return 0 unless @rows;
  my @domains = column_domains(\@rows);
  my @mutated;
  for my $ri (0 .. $#rows) {
    my @f = @{ $rows[$ri] };
    for my $ci (0 .. $#f) {
      my $name = $header->[$ci] // '';
      my $v = $f[$ci] // '';
      if ($name =~ /^(?:ID|.*REFERENCE|BATCHREF)$/ && length $v) {
        $f[$ci] = bump_token($v, $salt + $ri);
      }
      if ($name =~ /(?:^|)(?:EFFDATE|REQDATE|VALUEDATE|APPRDATE|CREATEDDATE)$/ ||
          ($name eq 'NEXTDATE' && $v =~ /^\d{8}$/ && $v ne '00000000')) {
        $f[$ci] = $target_date;
      }
      if (($name eq 'AMOUNT' || $name =~ /AMOUNT$/) && $v =~ /^\d+(?:\.\d+)?$/) {
        if (($ri + $salt) % 5 == 0) {
          my @bounds = qw(9999.99 10000.00 10000.01 0.01 25000.00 250000.00);
          $f[$ci] = $bounds[det($ri, $ci, $salt, scalar @bounds)];
        } else {
          my $cents = det($ri, $ci, $salt, 7919) + 1;
          $f[$ci] = sprintf('%.2f', $v + $cents / 100);
        }
      }
      if ($rotate_types && ($name eq 'CODE' || $name eq 'TYPE') && @{ $domains[$ci] } > 1) {
        my @d = grep { length($_) <= 4 } @{ $domains[$ci] };
        if (@d > 1) { $f[$ci] = $d[det($ri, $ci, $salt, scalar @d)]; }
      }
      if ($name eq 'ACCT' && @{ $domains[$ci] } > 1) {
        my @d = grep { /^\d{8,}$/ } @{ $domains[$ci] };
        if (@d > 1) { $f[$ci] = $d[det($ri, $ci, $salt + 3, scalar @d)]; }
      }
      if ($name eq 'STATUS' && $v =~ /^[A-Z]$/ && ($ri + $salt) % 4 == 0) { $f[$ci] = 'A'; }
    }
    push @mutated, join('|', @f);
  }

  # Add a few exact boundary rows cloned deterministically from rows that have an amount column.
  my @bounds = qw(10000.00 9999.99 10000.01 25000.00);
  my $added = 0;
  for my $ri (0 .. $#rows) {
    last if $added >= 4;
    my @f = @{ $rows[$ri] };
    my $amount_col = -1;
    for my $ci (0 .. $#f) {
      my $name = $header->[$ci] // '';
      if (($name eq 'AMOUNT' || $name =~ /AMOUNT$/) && ($f[$ci] // '') =~ /^\d+(?:\.\d+)?$/) { $amount_col = $ci; last; }
    }
    next if $amount_col < 0;
    for my $ci (0 .. $#f) {
      my $name = $header->[$ci] // '';
      $f[$ci] = bump_token($f[$ci], $salt + 91 + $ri) if $name =~ /^(?:ID|.*REFERENCE|BATCHREF)$/;
      $f[$ci] = $target_date if $name =~ /(?:^|)(?:EFFDATE|REQDATE|VALUEDATE|APPRDATE|CREATEDDATE)$/;
    }
    $f[$amount_col] = $bounds[($ri + $salt) % @bounds];
    push @mutated, join('|', @f);
    $added++;
  }

  open my $oh, '>', $outfile or die "$outfile: $!";
  for my $line (@$lines) {
    print $oh "$line\n" if $line =~ /^#/ || $line !~ /\S/;
  }
  print $oh "$_\n" for @mutated;
  close $oh;
  return 1;
}

sub set_field {
  my ($line, $off, $len, $value) = @_;
  substr($$line, $off, $len) = sprintf('%0*d', $len, $value % (10 ** $len));
}

sub mutate_ach {
  my ($in, $outfile, $target_date, $salt) = @_;
  open my $fh, '<', $in or die "$in: $!";
  my @lines = map { chomp; $_ } <$fh>;
  close $fh;
  return 0 unless @lines && length($lines[0]) == 94;
  my $yyMMdd = substr($target_date, 2, 6);
  my (@out, $fc_index);
  my ($batch_count, $file_entries, $file_hash, $file_debit, $file_credit) = (0, 0, 0, 0, 0);
  my ($entries, $hash, $debit, $credit, $clone_entry) = (0, 0, 0, 0, undef);
  my @bounds = qw(0001000000 0000999999 0001000001 0002500000 0000000001);
  my $finish_batch = sub {
    return unless defined $clone_entry;
    # One cloned boundary entry per batch is a new unseen ACH item. Its account, routing and
    # transaction class come from a real entry, while the amount and trace sequence are new.
    my $clone = $$clone_entry;
    substr($clone, 29, 10) = $bounds[($batch_count + $salt) % @bounds];
    my $seq = substr($clone, 87, 7);
    substr($clone, 87, 7) = sprintf('%07d', (int($seq) + 500 + $salt * 17 + $batch_count) % 10000000);
    push @out, $clone;
    my $amt = int(substr($clone, 29, 10));
    $entries++; $hash += int(substr($clone, 3, 8));
    if (substr($clone, 2, 1) =~ /^[6-9]$/) { $debit += $amt; } else { $credit += $amt; }
    $clone_entry = undef;
  };
  for my $line (@lines) {
    next if $line =~ /^9{94}$/; # regenerate block padding below
    my $type = substr($line, 0, 1);
    if ($type eq '1') {
      substr($line, 23, 6) = $yyMMdd;
    } elsif ($type eq '5') {
      $finish_batch->();
      substr($line, 69, 6) = $yyMMdd;
      $batch_count++;
      ($entries, $hash, $debit, $credit, $clone_entry) = (0, 0, 0, 0, undef);
    } elsif ($type eq '6') {
      my $normal = substr($line, 2, 1) =~ /^[27]$/;
      my $amt = int(substr($line, 29, 10));
      if ($normal) {
        if ((($entries + 1) + $salt) % 4 == 0) {
          $amt = int($bounds[($entries + $salt + $batch_count) % @bounds]);
        } else {
          $amt = ($amt + det($entries, 6, $salt, 7919) + 1) % 9999999999;
        }
        substr($line, 29, 10) = sprintf('%010d', $amt);
      }
      $entries++; $hash += int(substr($line, 3, 8));
      if (substr($line, 2, 1) =~ /^[6-9]$/) { $debit += $amt; } else { $credit += $amt; }
      push @out, $line;
      # Prefer an ordinary live entry (not a zero-dollar prenote or a return/NOC) as the clone.
      $clone_entry = \$out[-1] if $normal;
      next;
    } elsif ($type eq '7') {
      $entries++;
    } elsif ($type eq '8') {
      $finish_batch->();
      set_field(\$line, 4, 6, $entries);
      set_field(\$line, 10, 10, $hash % 10000000000);
      set_field(\$line, 20, 12, $debit);
      set_field(\$line, 32, 12, $credit);
      $file_entries += $entries; $file_hash += $hash; $file_debit += $debit; $file_credit += $credit;
    } elsif ($type eq '9' && !defined $fc_index) {
      $fc_index = scalar @out;
    }
    push @out, $line;
  }
  if (defined $fc_index) {
    my $base = scalar @out;
    my $pad = (10 - ($base % 10)) % 10;
    my $records = $base + $pad;
    my $line = $out[$fc_index];
    set_field(\$line, 1, 6, $batch_count);
    set_field(\$line, 7, 6, $records / 10);
    set_field(\$line, 13, 8, $file_entries);
    set_field(\$line, 21, 10, $file_hash % 10000000000);
    set_field(\$line, 31, 12, $file_debit);
    set_field(\$line, 43, 12, $file_credit);
    $out[$fc_index] = $line;
    push @out, ('9' x 94) x $pad;
  }
  open my $oh, '>', $outfile or die "$outfile: $!";
  print $oh "$_\n" for @out;
  close $oh;
  return 1;
}

sub copy_tree {
  my ($src, $dst, $target_date, $salt, $kind) = @_;
  make_path($dst);
  opendir my $dh, $src or die "$src: $!";
  for my $name (sort readdir $dh) {
    next if $name =~ /^\./;
    my $in = "$src/$name";
    next unless -f $in;
    my $outfile = "$dst/$name";
    my $mutated = 0;
    if ($kind eq 'seed' && $name eq 'payments.psv') {
      $mutated = mutate_psv($in, $outfile, $target_date, $salt, 0);
    } elsif ($kind eq 'input' && $name =~ /^daytran-.*\.psv$/) {
      $mutated = mutate_psv($in, $outfile, $target_date, $salt + 11);
    } elsif ($kind eq 'input' && $name =~ /\.ach$/) {
      $mutated = mutate_ach($in, $outfile, $target_date, $salt + 23);
    }
    copy($in, $outfile) or die "copy $in $outfile: $!" unless $mutated;
  }
  closedir $dh;
}

copy_tree("$root/data/seed",  "$out/seed-day2",  20261001, 1, 'seed');
copy_tree("$root/data/input", "$out/input-day2", 20261001, 2, 'input');
copy_tree("$root/data/seed",  "$out/seed-ye",    20261231, 3, 'seed');
copy_tree("$root/data/input", "$out/input-ye",   20261231, 4, 'input');
print "perturbed unseen inputs in $out (seed $seed)\n";
