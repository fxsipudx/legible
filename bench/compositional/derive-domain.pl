#!/usr/bin/perl
# derive-domain.pl MANIFEST SPEC CORPUS-ROOT > domain.txt
#        derive-domain.pl --record-end MANIFEST FIELD
# Resolves a domain specification written by field name into the OFF:LEN domain format read
# by patch-domain-contract.pl, using the layout in Legible's manifest.json. No byte offsets,
# lengths or column numbers are written by hand.
#
# SPEC lines (blank lines and '#' comments ignored), tab-separated:
#   FIELD[+FIELD...][(N-M)]  SOURCE[;SOURCE...]  [INVALID|auto]
# FIELD   a data name (qualify with "X OF Y" only if ambiguous); several fields joined by '+'
#         form one group whose values move together; (N-M) repeats the group for occurrences
#         N..M of the enclosing OCCURS table.
# SOURCE  88                  the field's own 88-level values (single-field groups)
#         cpy88:FILE:NAME     88-level values of NAME in copybook FILE
#         FILE:COL[+COL]      columns, by header name, of a pipe-separated seed file
#         cpy:FILE:S-E[+S-E]  character ranges (1-based) of each VALUE literal in copybook FILE
#         values:A|B          literal values
#         blank               spaces
#         a source suffixed @sort has its values sorted
# INVALID a '|'-separated invalid class, or auto (default): a value outside the domain.
# Values are fitted to each field: alphanumeric fields are padded with spaces, numeric DISPLAY
# fields with leading zeros.
use strict; use warnings;
use JSON::PP;

sub load_manifest {
  my ($path) = @_;
  open my $fh, '<', $path or die "$path: $!";
  local $/; my $m = decode_json(<$fh>); close $fh;
  return $m->{data_layout};
}

sub find_item {
  my ($items, $want) = @_;
  my $uq = uc $want;
  my @hits = grep {
    my $n = uc $items->[$_]{name};
    $n eq $uq || $n =~ /^\Q$uq\E OF /;
  } 0 .. $#$items;
  my @linkage = grep { $items->[$_]{section} eq 'LINKAGE' } @hits;
  @hits = @linkage if @linkage;
  die "field $want not found in manifest\n" unless @hits;
  die "field $want is ambiguous: " . join(', ', map { $items->[$_]{name} } @hits) . "\n" if @hits > 1;
  return $hits[0];
}

sub occurs_stride {
  my ($items, $index) = @_;
  my $p = $items->[$index]{parent};
  while (defined $p) {
    return $items->[$p]{stride} if $items->[$p]{occurs} > 1;
    $p = $items->[$p]{parent};
  }
  return undef;
}

if (@ARGV && $ARGV[0] eq '--record-end') {
  my (undef, $manifest, $field) = @ARGV;
  my $items = load_manifest($manifest);
  my $i = find_item($items, $field);
  print $items->[$i]{byte_offset} + $items->[$i]{byte_length}, "\n";
  exit 0;
}

my ($manifest, $spec, $root) = @ARGV;
my $items = load_manifest($manifest);

sub find_file {
  my ($name) = @_;
  for my $dir ("$root/data/seed", "$root/data/input", "$root/src/copybooks") {
    return "$dir/$name" if -f "$dir/$name";
  }
  die "reference file $name not found under $root\n";
}

sub psv_values {
  my ($file, $cols) = @_;
  open my $fh, '<', find_file($file) or die;
  my (@header, @rows);
  while (my $line = <$fh>) {
    chomp $line;
    if ($line =~ /^#\s*(.*\|.*)$/) { @header = split /\|/, $1; next; }
    next if $line =~ /^#/ || $line !~ /\S/;
    push @rows, [split /\|/, $line, -1];
  }
  my @idx = map { my $c = $_; my ($k) = grep { $header[$_] eq $c } 0 .. $#header;
                  die "column $c not in $file\n" unless defined $k; $k } split /\+/, $cols;
  return map { my $r = $_; [map { $r->[$_] // '' } @idx] } @rows;
}

sub cpy_values {
  my ($file, $ranges) = @_;
  open my $fh, '<', find_file($file) or die; local $/; my $text = <$fh>;
  my @out;
  while ($text =~ /VALUE\s+'([^']*)'/g) {
    my $lit = $1;
    push @out, [map { my ($s, $e) = split /-/; $e //= $s; substr($lit . (' ' x $e), $s - 1, $e - $s + 1) } split /\+/, $ranges];
  }
  return @out;
}

sub cpy88_values {
  my ($file, $name) = @_;
  open my $fh, '<', find_file($file) or die; my @lines = <$fh>;
  my (@out, $in);
  for my $l (@lines) {
    next if length($l) > 6 && substr($l, 6, 1) eq '*';
    if ($l =~ /^\s+88\s+\S+\s+VALUES?\s+(.*)$/) {
      if ($in) { my $v = $1; push @out, map { [$_] } ($v =~ /'([^']*)'/g); }
      next;
    }
    if ($l =~ /^\s{7,}\d\d\s+([A-Z0-9-]+)/) { $in = ($1 eq uc $name); next; }
  }
  die "no 88-levels for $name in $file\n" unless @out;
  return @out;
}

sub fit {
  my ($item, $value) = @_;
  my $len = $item->{byte_length};
  my $numeric = ($item->{pic} // '') =~ /^S?9/ && $item->{usage} eq 'DISPLAY';
  if ($numeric) { $value = ('0' x $len) . $value; return substr($value, -$len); }
  return substr($value . (' ' x $len), 0, $len);
}

open my $sf, '<', $spec or die "$spec: $!";
while (my $line = <$sf>) {
  chomp $line;
  next if $line =~ /^\s*(#|$)/;
  my ($fields, $sources, $invalid) = split /\t+/, $line;
  my ($names, $occ) = $fields =~ /^(.*?)(?:\((\d+-\d+)\))?$/;
  my @fi = map { find_item($items, $_) } split /\+/, $names;
  my @values;
  for my $entry (split /;/, $sources) {
    my ($src, $sorted) = $entry =~ /^(.*?)(\@sort)?$/;
    my @got;
    if ($src eq '88') {
      die "88 source needs a single field\n" if @fi != 1;
      @got = map { [$_] } @{$items->[$fi[0]]{condition_values}};
    } elsif ($src eq 'blank') { @got = ([map { '' } @fi]); }
    elsif ($src =~ /^values:(.*)$/) { @got = map { [$_] } split /\|/, $1; }
    elsif ($src =~ /^cpy88:([^:]+):(.+)$/) { @got = cpy88_values($1, $2); }
    elsif ($src =~ /^cpy:([^:]+):(.+)$/) { @got = cpy_values($1, $2); }
    elsif ($src =~ /^([^:]+):(.+)$/) { @got = psv_values($1, $2); }
    else { die "unknown source $src\n"; }
    # @sort: order this source's values (as fitted to the fields)
    if ($sorted) {
      my $key = sub { my $t = shift; join '', map { fit($items->[$fi[$_]], $t->[$_] // '') } 0 .. $#fi };
      @got = sort { $key->($a) cmp $key->($b) } @got;
    }
    push @values, @got;
  }
  # fit each value tuple to its fields and drop duplicates
  my (%seen, @valid);
  for my $t (@values) {
    die "source gives " . scalar(@$t) . " values for " . scalar(@fi) . " fields in: $line\n" if @$t != @fi;
    my $v = join '', map { fit($items->[$fi[$_]], $t->[$_]) } 0 .. $#fi;
    push @valid, $v unless $seen{$v}++;
  }
  die "no values for $fields\n" unless @valid;
  my @bad;
  if (!defined $invalid || $invalid eq 'auto') {
    for my $c ('Z', '#', '9', '0') {
      my $v = join '', map { my $it = $items->[$_]; fit($it, $c x $it->{byte_length}) } @fi;
      if (!$seen{$v}) { @bad = ($v); last; }
    }
  } else {
    @bad = map { my @p = split /,/, $_; join '', map { fit($items->[$fi[$_]], $p[$_] // '') } 0 .. $#fi } split /\|/, $invalid;
  }
  my @reps = defined $occ ? do { my ($a, $b) = split /-/, $occ; ($a .. $b) } : (1);
  for my $n (@reps) {
    my @spec = map {
      my $it = $items->[$_];
      my $off = $it->{byte_offset};
      if ($n > 1) { my $s = occurs_stride($items, $_) // die "$it->{name} is not in an OCCURS table\n"; $off += ($n - 1) * $s; }
      "$off:$it->{byte_length}";
    } @fi;
    print "# $fields" . (defined $occ ? " occurrence $n" : '') . ": $sources\n";
    print join(',', @spec), "\t", join('|', @valid), (@bad ? "\t" . join('|', @bad) : ''), "\n";
  }
}
