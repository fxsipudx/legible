#!/usr/bin/perl
# checkpoint-watch.pl FILE DIR [INTERVAL_S] - archive every distinct version of FILE while an
# agent works, from outside its sandbox (the agent sees no change to its workspace or tools).
#
# Polls FILE (default every 0.2 s) and, whenever its content changes, writes an immutable copy
# DIR/NNNN.java and appends `NNNN<TAB>epoch_ms<TAB>sha256<TAB>bytes` to DIR/index.tsv. A version
# that exists for less than one interval can be missed; agents edit and then compile/verify,
# which takes seconds, so every verified version is captured. Stops when DIR/STOP appears
# (agent.sh creates it after the agent exits, then the final version is taken).
use strict;
use warnings;
use Digest::SHA qw(sha256_hex);
use Time::HiRes qw(sleep time);

my ($file, $dir, $interval) = @ARGV;
die "usage: checkpoint-watch.pl FILE DIR [INTERVAL_S]\n" unless defined $dir;
$interval //= 0.2;
mkdir $dir unless -d $dir;
my ($last, $n) = ('', 0);

sub take {
  open my $in, '<:raw', $file or return;
  local $/;
  my $data = <$in>;
  close $in;
  return unless defined $data;
  my $sha = sha256_hex($data);
  return if $sha eq $last;
  $last = $sha;
  my $id = sprintf '%04d', ++$n;
  open my $out, '>:raw', "$dir/$id.java" or die "$dir/$id.java: $!";
  print $out $data;
  close $out;
  chmod 0444, "$dir/$id.java";
  open my $idx, '>>', "$dir/index.tsv" or die "$dir/index.tsv: $!";
  printf $idx "%s\t%d\t%s\t%d\n", $id, int(time * 1000), $sha, length $data;
  close $idx;
}

until (-e "$dir/STOP") {
  take();
  sleep $interval;
}
take();    # the final version, after the agent has exited
