#!/usr/bin/perl
# auto-domain.pl MANIFEST CORPUS-ROOT MODULE > domain.txt
# Zero-configuration domain derivation. It uses only generic evidence: 88-level values in the
# module's own linkage layout, literals MOVEd to linkage fields by batch callers, 88-level values
# of those source fields in copybooks, and discrete same-named PSV columns. No module names or
# byte offsets are hardcoded here. If nothing can be derived, the output is simply empty.
use strict; use warnings;
use JSON::PP;

my ($manifest_path, $root, $module) = @ARGV;
die "usage: auto-domain.pl MANIFEST CORPUS-ROOT MODULE\n" unless defined $module;
open my $mh, '<', $manifest_path or die "$manifest_path: $!";
my $manifest = decode_json(do { local $/; <$mh> });
close $mh;
my $items = $manifest->{data_layout} // [];

sub simple_name {
  my ($name) = @_;
  return (split / OF /, uc $name)[0];
}

my (%linkage, @linkage_order);
for my $i (0 .. $#$items) {
  my $it = $items->[$i];
  next unless ($it->{section} // '') eq 'LINKAGE';
  next unless defined $it->{pic};
  next unless ($it->{byte_length} // 0) > 0;
  my $simple = simple_name($it->{name});
  if (!exists $linkage{$simple}) {
    $linkage{$simple} = $i;
    push @linkage_order, $simple;
  }
}

my (%values, %seen_value);
sub add_value {
  my ($field, $value) = @_;
  return unless defined $field && exists $linkage{$field};
  return unless defined $value;
  $value =~ s/[\r\n\t]//g;
  return if length($value) > 80;
  return if $seen_value{$field}{$value}++;
  push @{ $values{$field} }, $value;
}

# 1. The strongest evidence: the linkage item's own 88-level condition values.
for my $field (@linkage_order) {
  my $it = $items->[ $linkage{$field} ];
  next unless ($it->{usage} // 'DISPLAY') eq 'DISPLAY';
  add_value($field, $_) for @{ $it->{condition_values} // [] };
}

sub strip_refmod {
  my ($name) = @_;
  $name =~ s/\([^)]*\)//g;
  $name =~ s/\s+OF\s+.*$//i;
  return uc $name;
}

# 2. 88-levels of a source data name, searched generically in every copybook.
my %cpy88_cache;
sub copybook88_values {
  my ($want) = @_;
  $want = uc $want;
  return @{ $cpy88_cache{$want} } if exists $cpy88_cache{$want};
  my @out;
  for my $cpy (sort glob("$root/src/copybooks/*.cpy")) {
    open my $fh, '<', $cpy or next;
    my ($inside, $parent_level) = (0, 99);
    while (my $line = <$fh>) {
      next if length($line) > 6 && substr($line, 6, 1) eq '*';
      if ($line =~ /^\s{7,}(\d\d)\s+([A-Z0-9-]+)/i) {
        my ($level, $name) = (int($1), uc $2);
        $inside = 0 if $inside && $level <= $parent_level;
        if ($name eq $want) { $inside = 1; $parent_level = $level; }
      }
      if ($inside && $line =~ /^\s+88\s+\S+\s+VALUES?\s+(.+)$/i) {
        my $vals = $1;
        push @out, $vals =~ /'([^']*)'|"([^"]*)"/g;
      }
    }
    close $fh;
  }
  my %seen; @out = grep { !$seen{$_}++ } grep defined, @out;
  $cpy88_cache{$want} = [@out];
  return @out;
}

# 3. Level-01 VALUE tables in copybooks (for example hardcoded code/chart tables). The parser is
# generic: literals before a REDEFINES are the rows, elementary PIC X fields after it describe the
# columns, and a caller source field matches by leaf name and/or copybook-name similarity.
my %table_cache;
sub copybook_tables {
  my ($cpy) = @_;
  return @{ $table_cache{$cpy} } if exists $table_cache{$cpy};
  open my $fh, '<', $cpy or return ();
  my $text = do { local $/; <$fh> };
  close $fh;
  my @tables;
  while ($text =~ /^\s+01\s+([A-Z0-9-]+)\s+REDEFINES\s+([A-Z0-9-]+)\s*\.(.*?)(?=^\s+01\s|\z)/msgi) {
    my ($name, $values_name, $body) = (uc $1, uc $2, $3);
    my $values_pat = quotemeta($values_name);
    my ($values_text) = $text =~ /^\s+01\s+$values_pat\s*\.(.*?)(?=^\s+01\s)/msi;
    next unless defined $values_text;
    my @rows = $values_text =~ /VALUE\s*'([^']*)'/gsi;
    next unless @rows;
    my (@fields, $pos);
    $pos = 0;
    while ($body =~ /^\s+\d\d\s+([A-Z0-9-]+)\s+PIC\s+X\((\d+)\)/mgi) {
      push @fields, { name => uc $1, offset => $pos, length => int($2) };
      $pos += int($2);
    }
    next unless @fields;
    push @tables, { copybook => uc((split '/', $cpy)[-1]), rows => [@rows], fields => [@fields] };
  }
  $table_cache{$cpy} = [@tables];
  return @tables;
}

sub table_values_for_source {
  my ($source) = @_;
  my @parts = split /-/, uc $source;
  my $leaf = $parts[-1] // '';
  my $tail = @parts > 1 ? join('-', @parts[1 .. $#parts]) : $leaf;
  my $compact = join '', @parts;
  my (@best, $best_score);
  for my $cpy (sort glob("$root/src/copybooks/*.cpy")) {
    my $base = uc((split '/', $cpy)[-1]);
    $base =~ s/\.CPY$//; $base =~ s/[^A-Z0-9]//g;
    for my $table (copybook_tables($cpy)) {
      for my $field (@{ $table->{fields} }) {
        my @fparts = split /-/, $field->{name};
        my $field_tail = @fparts > 1 ? join('-', @fparts[1 .. $#fparts]) : ($fparts[-1] // '');
        my $base_similar = index($base, $compact) >= 0 || index($compact, $base) >= 0 ||
          (@parts > 1 && index($base, $parts[0]) >= 0);
        next unless $field_tail eq $tail || (($fparts[-1] // '') eq $leaf && $base_similar);
        my $score = 2;
        $score += 3 if index($base, $compact) >= 0 || index($compact, $base) >= 0;
        $score += 1 if @parts > 1 && index($base, $parts[0]) >= 0;
        $score += 1 if $field_tail eq $tail;
        if (!defined $best_score || $score > $best_score) { @best = (); $best_score = $score; }
        if ($score == $best_score) {
          push @best, map { substr($_ . (' ' x $field->{length}), $field->{offset}, $field->{length}) } @{ $table->{rows} };
        }
      }
    }
  }
  my (%seen, @out);
  for my $v (@best) {
    $v =~ s/\s+$//;
    push @out, $v if length $v && !$seen{$v}++;
  }
  return @out;
}

# 3. Discrete PSV columns. COBOL copybooks conventionally prefix every field with the record
# name, so compare the tail after that first token with PSV headers. Exact and abbreviated
# multi-token matches win over a generic shared leaf such as CODE; a bare leaf suffix is too
# weak by itself (it is how transaction codes would otherwise contaminate product codes).
sub is_subsequence {
  my ($short, $long) = @_;
  my $pos = 0;
  for my $ch (split //, $long) {
    $pos++ if $pos < length($short) && substr($short, $pos, 1) eq $ch;
  }
  return $pos == length($short);
}

sub semantic_header_score {
  my ($name, $header) = @_;
  my @parts = grep length, split /[-_]/, uc $name;
  shift @parts if @parts > 1;
  return 0 unless @parts;
  $header =~ s/[^A-Z0-9]//g;
  my $compact = join '', @parts;
  return 12 if $header eq $compact;
  my $score = 0;
  for my $ti (0 .. $#parts) {
    my $token = $parts[$ti];
    next if length($token) < 2;
    if ($header eq $token) {
      # In a multi-token tail, CODE/TYPE-like final tokens are generic classifiers. They are
      # corroborating evidence, but must not outrank an abbreviation of the leading qualifier.
      $score += (@parts > 1 && $ti == $#parts) ? 2 : 8;
      next;
    }
    my $min = length($token) < length($header) ? length($token) : length($header);
    if ($min >= 3 && (index($token, $header) == 0 || index($header, $token) == 0)) {
      $score += $min >= 4 ? 5 : 4;
      next;
    }
    if (length($header) >= 3 && length($header) < length($token) && is_subsequence($header, $token)) {
      $score += 4;
      next;
    }
    my $abbrev = 0;
    # Consonant-style suffix abbreviations (CTRY for COUNTRY) are useful only when another
    # token in a multi-token source name corroborates the column. For a one-token tail they
    # are far too ambiguous (CTRY would otherwise also look like CATEGORY).
    for my $pos (@parts > 1 ? (1 .. length($header) - 3) : ()) {
      my $suffix = substr($header, $pos);
      if (length($suffix) >= 3 && length($suffix) < length($token) &&
          substr($suffix, 0, 1) eq substr($token, 0, 1) && is_subsequence($suffix, $token)) {
        $abbrev = 1;
        last;
      }
    }
    if ($abbrev) { $score += 4; next; }
    $score += 2 if length($token) >= 4 && $header =~ /\Q$token\E$/;
  }
  return $score;
}

my %psv_cache;
sub psv_column_values {
  my (@names) = @_;
  my $key = join '|', sort map { uc } grep length, @names;
  return @{ $psv_cache{$key} } if exists $psv_cache{$key};
  my (%column_values, %column_score, $best_score);
  for my $file (sort glob("$root/data/seed/*.psv"), sort glob("$root/data/input/*.psv")) {
    open my $fh, '<', $file or next;
    my (@header, @rows);
    while (my $line = <$fh>) {
      chomp $line;
      if ($line =~ /^#\s*(.*\|.*)$/) { @header = map { uc } split /\|/, $1 unless @header; next; }
      next if $line =~ /^#/ || $line !~ /\S/;
      push @rows, [split /\|/, $line, -1];
    }
    close $fh;
    next unless @header;
    for my $ci (0 .. $#header) {
      next if $header[$ci] =~ /^(ID|.*ACCT.*|.*AMOUNT.*|.*DATE.*|.*TIME.*|DESC|.*TEXT.*|.*NAME.*|.*ADDR.*|REFERENCE)$/;
      my $score = 0;
      for my $name (@names) {
        my $nscore = semantic_header_score($name, $header[$ci]);
        $score = $nscore if $nscore > $score;
      }
      next if $score < 4;
      my %uniq;
      for my $r (@rows) {
        my $v = $r->[$ci] // '';
        next unless length $v && length($v) <= 20;
        $uniq{$v} = 1;
      }
      next unless keys(%uniq) && keys(%uniq) <= 50;
      $column_score{"$file:$ci"} = $score;
      $column_values{"$file:$ci"} = [sort keys %uniq];
      $best_score = $score if !defined($best_score) || $score > $best_score;
    }
  }
  my @out;
  for my $col (sort keys %column_values) {
    next unless defined $best_score && $column_score{$col} == $best_score;
    push @out, @{ $column_values{$col} };
  }
  my %seen; @out = grep { !$seen{$_}++ } @out;
  $psv_cache{$key} = [@out];
  return @out;
}

# 4. Batch callers: literals and source-field evidence for MOVE <src> TO <linkage-field>.
for my $caller (sort glob("$root/src/cobol/batch/*.cbl")) {
  open my $fh, '<', $caller or next;
  my @lines = <$fh>;
  close $fh;
  next unless grep /CALL\s+['"]\Q$module\E['"]/i, @lines;
  for my $line (@lines) {
    next if length($line) > 6 && substr($line, 6, 1) eq '*';
    next unless $line =~ /\bMOVE\s+(.+?)\s+TO\s+(.+)$/i;
    my ($src, $targets) = (uc $1, uc $2);
    $targets =~ s/\..*$//;
    for my $target (split /\s+/, $targets) {
      $target =~ s/[.,]$//;
      $target = strip_refmod($target);
      next unless exists $linkage{$target};
      if ($src =~ /^'([^']*)'/ || $src =~ /^"([^"]*)"/) {
        add_value($target, $1);
      } elsif ($src =~ /^(?:SPACES?|LOW-VALUES?)$/) {
        add_value($target, '');
      } else {
        my $source = strip_refmod((split /\s+/, $src)[0] // '');
        next unless $source =~ /^[A-Z0-9-]+$/;
        my @cv = copybook88_values($source);
        if (@cv) {
          add_value($target, $_) for @cv;
        } else {
          my @tv = table_values_for_source($source);
          if (@tv) {
            add_value($target, $_) for @tv;
          } elsif ($source !~ /(?:^|-)(?:ID|ACCT|REFERENCE|DESC|TEXT|NAME|ADDR|DATE|TIME|AMOUNT|BALANCE|LIMIT|COUNT|SCORE)(?:-|$)/ && $target !~ /(?:^|-)(?:ID|ACCT|REFERENCE|DESC|TEXT|NAME|ADDR|DATE|TIME|AMOUNT|BALANCE|LIMIT|COUNT|SCORE)(?:-|$)/) {
            my @pv = psv_column_values($source);
            @pv = psv_column_values($target) if !@pv && $target ne $source;
            add_value($target, $_) for @pv;
          }
        }
      }
    }
  }
}

sub fit_value {
  my ($it, $value, $width) = @_;
  my $numeric = ($it->{pic} // '') =~ /^S?9/ && ($it->{usage} // '') eq 'DISPLAY';
  if ($numeric) { $value =~ s/\D//g; $value = ('0' x $width) . $value; return substr($value, -$width); }
  return substr($value . (' ' x $width), 0, $width);
}

sub occurs_repeat {
  my ($index) = @_;
  my $it = $items->[$index];
  return ($it->{occurs}, $it->{stride}) if ($it->{occurs} // 1) > 1;
  my $p = $it->{parent};
  while (defined $p) {
    return ($items->[$p]{occurs}, $items->[$p]{stride}) if ($items->[$p]{occurs} // 1) > 1;
    $p = $items->[$p]{parent};
  }
  return (1, $it->{stride} // $it->{byte_length});
}

my $groups = 0;
for my $field (@linkage_order) {
  my $index = $linkage{$field};
  my $it = $items->[$index];
  next unless ($it->{usage} // 'DISPLAY') eq 'DISPLAY';
  my @raw = @{ $values{$field} // [] };
  next unless @raw;
  my ($occurs, $stride) = occurs_repeat($index);
  my $reps = $occurs > 1 ? ($occurs < 4 ? $occurs : 4) : 1;
  my $width = ($it->{occurs} // 1) > 1 ? ($it->{element_byte_length} // $it->{byte_length}) : $it->{byte_length};
  next unless $width > 0;
  my (%seen, @valid);
  for my $v (@raw) {
    my $fit = fit_value($it, $v, $width);
    push @valid, $fit unless $seen{$fit}++;
  }
  next unless @valid;
  my $bad = '';
  for my $ch ('Z', '#', '9', '0', '!') {
    my $candidate = fit_value($it, $ch x $width, $width);
    if (!$seen{$candidate}) { $bad = $candidate; last; }
  }
  for my $n (1 .. $reps) {
    my $off = $it->{byte_offset} + ($n - 1) * ($stride // 0);
    print "# $field" . ($reps > 1 ? " occurrence $n" : '') . ": automatic caller/copybook/reference domain\n";
    print "$off:$width\t", join('|', @valid), (length $bad ? "\t$bad" : ''), "\n";
    $groups++;
  }
}
exit 0;
