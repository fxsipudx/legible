#!/bin/bash
# checkpoints.sh RUNDIR [CASES] -> RUNDIR/checkpoints.tsv: one row per archived version of the
# agent's CandidateProgram.java (agent.sh + checkpoint-watch.pl), labelled after the session:
#
#   id  t_s  sha12  dev_check  role  agent_checks  fresh_in  cached_in  out_tokens  [native_exact
#   broke_vs_prev  fixed_vs_prev  broke_vs_first_pass]
#
# dev_check   the agent's own check re-run on this version with the agent's tool binary
#             (run.json tool_binary; `verify-java --runs 500 --seed 1 --valid-only
#             --standalone-candidate`): ok | mismatch | error (compile failure, etc.) | timeout
# role        stub (the generated starting file), first-compile (first version the check could
#             run), first-pass (first ok), final (the submission: last version), otherwise edit
# agent_checks  verify-java invocations the agent made while this version was current (transcript)
# *_in, out_tokens  cumulative transcript usage up to this version's timestamp
# With CASES (hybrid/replay.sh format), every version is also run against native COBOL through
# the live shim; broke/fixed count cases whose exact native match changed. Hidden results are
# never fed back to the agent and never select the submission (see agent.sh).
# Needs MODULE and OUT as for agent.sh (OUT/translate for the shim); bounded per AGENTS.md.
set -euo pipefail
. "$(cd "$(dirname "$0")/.." && pwd)/common.sh"
RUN=$1; cases=${2:-}
CK="$RUN/checkpoints"; [ -f "$CK/index.tsv" ] || { echo "no $CK/index.tsv" >&2; exit 2; }
tool=$(perl -MJSON::PP -0e 'print decode_json(<>)->{tool_binary}' < "$RUN/run.json")
started=$(perl -MJSON::PP -0e 'print decode_json(<>)->{started_epoch}' < "$RUN/run.json")
W="$RUN/check"; rm -rf "${W:?}"; mkdir -p "$W"

# 1. the agent's own check on every version
while IFS=$'\t' read -r id _ _ _; do
  d="$W/$id"; mkdir -p "$d"
  (cd "$RUN/workspace-template" && tar cf - --exclude ./CandidateProgram.stub.java .) | (cd "$d" && tar xf -)
  cp "$CK/$id.java" "$d/CandidateProgram.java"
  rc=0
  (cd "$d" && run_bounded 180 "$tool" verify-java --dir . --runs 500 --seed 1 --valid-only --standalone-candidate) \
    > "$d.out" 2>&1 || rc=$?
  s=$(grep -o 'verify-java status=[a-z]*' "$d.out" | head -1 | sed 's/.*=//')
  [ "$rc" -eq 124 ] && s=timeout
  printf "%s\t%s\n" "$id" "${s:-error}"
done < "$CK/index.tsv" > "$W/dev.tsv"

# 2. optional native replay of every version
if [ -n "$cases" ]; then
  specs=(); while IFS=$'\t' read -r id _ _ _; do specs+=("c$id=$CK/$id.java"); done < "$CK/index.tsv"
  "$HERE/hybrid/replay.sh" "$cases" "$W/replay" "${specs[@]}" > /dev/null
fi

# 3. join: transcript usage, agent checks, roles, replay deltas
perl -MJSON::PP -MTime::Local -e '
  my ($run, $started, $cases) = @ARGV;
  sub slurp { local $/; open my $f, "<", $_[0] or return undef; my $x = <$f>; close $f; $x }
  my @ck = map { [split /\t/] } grep { length } split /\n/, slurp("$run/checkpoints/index.tsv");
  my %dev = map { split /\t/ } grep { length } split /\n/, slurp("$run/check/dev.tsv");
  sub ts { my ($y,$mo,$d,$h,$mi,$s,$tz) = $_[0] =~ /^(\d+)-(\d+)-(\d+)T(\d+):(\d+):([\d.]+)(Z|[+-]\d\d:\d\d)?/ or return undef;
           my $t = timegm(0,$mi,$h,$d,$mo-1,$y) + $s;
           if ($tz && $tz =~ /([+-])(\d\d):(\d\d)/) { $t -= ($1 eq "+" ? 1 : -1) * ($2*3600 + $3*60) } $t * 1000 }
  my @steps;
  if (my $t = slurp("$run/transcript.atif.json")) {
    for my $s (@{ decode_json($t)->{steps} || [] }) {
      my $ms = ts($s->{timestamp} // "") // next;
      my $m = $s->{metrics} || {};
      my $verify = grep { encode_json($_->{arguments} // {}) =~ /verify-java/ } @{ $s->{tool_calls} || [] };
      push @steps, { ms => $ms, prompt => $m->{prompt_tokens} // 0, cached => $m->{cached_tokens} // 0,
                     out => $m->{completion_tokens} // 0, verify => $verify };
    }
  }
  @steps = sort { $a->{ms} <=> $b->{ms} } @steps;
  # a verify call at step i ran on the version current when the next step began
  my %checks;
  for my $i (0 .. $#steps) {
    next unless $steps[$i]{verify};
    my $end = $i < $#steps ? $steps[$i + 1]{ms} : 9e15;
    my $cur; for (@ck) { $cur = $_->[0] if $_->[1] <= $end } $checks{$cur} += $steps[$i]{verify} if $cur;
  }
  my (%native, @order);
  if ($cases) {
    for my $c (@ck) {
      my $f = "$run/check/replay/c$c->[0].out"; my $n = "$run/check/replay/native.out";
      my @a = split /\n/, slurp($n) // ""; my @b = split /\n/, slurp($f) // "";
      $native{$c->[0]} = [ map { defined $b[$_] && $a[$_] eq $b[$_] ? 1 : 0 } 0 .. $#a ];
    }
  }
  my $stub = do { my $x = slurp("$run/workspace-template/CandidateProgram.stub.java") // "";
                  require Digest::SHA; Digest::SHA::sha256_hex($x) };
  my ($first_compile, $first_pass);
  for (@ck) { next if $_->[2] eq $stub; my $d = $dev{$_->[0]} // "error";
    $first_compile //= $_->[0] if $d ne "error" && $d ne "timeout"; $first_pass //= $_->[0] if $d eq "ok" }
  my @cols = qw(id t_s sha12 dev_check role agent_checks fresh_in cached_in out_tokens);
  push @cols, qw(native_exact broke_vs_prev fixed_vs_prev broke_vs_first_pass) if $cases;
  print join("\t", @cols), "\n";
  my $prev;
  for my $i (0 .. $#ck) {
    my ($id, $ms, $sha) = @{ $ck[$i] };
    my ($p, $c, $o) = (0, 0, 0);
    for (@steps) { last if $_->{ms} > $ms; $p += $_->{prompt}; $c += $_->{cached}; $o += $_->{out} }
    my $role = $sha eq $stub ? "stub" : $i == $#ck ? "final" : ($first_pass // "") eq $id ? "first-pass"
             : ($first_compile // "") eq $id ? "first-compile" : "edit";
    $role = "first-pass+final" if $i == $#ck && ($first_pass // "") eq $id;
    my @row = ($id, sprintf("%.1f", $ms / 1000 - $started), substr($sha, 0, 12), $dev{$id} // "error",
               $role, $checks{$id} // 0, $p - $c, $c, $o);
    if ($cases) {
      my $v = $native{$id}; my $exact = 0; $exact += $_ for @$v;
      my ($broke, $fixed, $bfp) = (0, 0, "-");
      if ($prev) { for (0 .. $#$v) { $broke++ if $prev->[$_] && !$v->[$_]; $fixed++ if !$prev->[$_] && $v->[$_] } }
      if (defined $first_pass && $id ge $first_pass) { my $fp = $native{$first_pass}; $bfp = 0;
        for (0 .. $#$v) { $bfp++ if $fp->[$_] && !$v->[$_] } }
      push @row, "$exact/" . scalar(@$v), $broke, $fixed, $bfp;
      $prev = $v;
    }
    print join("\t", @row), "\n";
  }
' "$RUN" "$started" "$cases" > "$RUN/checkpoints.tsv"
cat "$RUN/checkpoints.tsv"
