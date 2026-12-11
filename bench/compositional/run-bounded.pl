#!/usr/bin/perl
# run-bounded.pl WALL_SECS CMD [ARGS...]
# Enforces a hard wall-clock + OS CPU-time ceiling on an entire process group so
# infinite loops in native COBOL binaries, JVMs, or shell pipelines can never hang.
# Exits 124 on timeout after killing the entire process group (-PGID).
use strict;
use warnings;
use POSIX qw(setsid WNOHANG);

my $secs = shift @ARGV;
die "usage: run-bounded.pl WALL_SECS CMD [ARGS...]\n"
  unless defined $secs && $secs =~ /^\d+$/ && $secs > 0 && @ARGV;

my $pid = fork();
die "fork failed: $!\n" unless defined $pid;

if ($pid == 0) {
  setsid() or die "setsid failed: $!\n";
  my $cpu = $secs * 4 + 5;
  exec '/bin/sh', '-c', "ulimit -t $cpu 2>/dev/null; exec \"\$@\"", 'run-bounded', @ARGV
    or exit 127;
}

my $timed_out = 0;
local $SIG{ALRM} = sub {
  $timed_out = 1;
  kill 'TERM', -$pid;
  select(undef, undef, undef, 0.2);
  kill 'KILL', -$pid;
};
local $SIG{TERM} = sub { kill 'KILL', -$pid; exit 143; };
local $SIG{INT}  = sub { kill 'KILL', -$pid; exit 130; };

alarm($secs);
my $reaped = waitpid($pid, 0);
alarm(0);

if ($timed_out) {
  kill 'KILL', -$pid;
  while (waitpid($pid, WNOHANG) > 0) {}
  exit 124;
}

exit 125 if $reaped < 0;
if (($? & 127) != 0) {
  my $sig = $? & 127;
  # SIGXCPU (24 on macOS/Linux) or SIGKILL from ulimit -t -> normalize to timeout 124
  exit 124 if $sig == 24;
  exit(128 + $sig);
}
exit($? >> 8);
