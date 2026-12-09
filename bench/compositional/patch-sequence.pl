#!/usr/bin/perl
# patch-sequence.pl EquivalenceHarness.java > patched
# Adds an env-gated sequential mode: SEQUENCE=K makes each run K successive CALLs against one
# run unit per side (oracle, candidate), as COBOL does:
#  - one Stage0Program and one CandidateProgram instance per sequence, so a candidate that keeps
#    state in Java fields is exercised across calls (and a leaked field is not wiped for free);
#  - one HostEnv per side per sequence (its seed follows the call, its trace is per call), so
#    file and coupled-callee state also persist;
#  - WORKING-STORAGE and INDEXED BY values carried in the context between calls.
# Each call gets fresh linkage from its own seed; linkage, RETURN-CODE and host trace are
# compared after every call. While a sequence runs, RUN_UNIT_STORAGE / RUN_UNIT_INDEXES hold the
# oracle's current run-unit state, so boundary and search probes start from it (probeContext).
undef $/; $_ = <>;
my $probe_helpers = <<'JAVA';
  /** Oracle run-unit state while a sequence runs (null otherwise); probes start from it. */
  static Map<String, byte[]> RUN_UNIT_STORAGE;
  static Map<String, Integer> RUN_UNIT_INDEXES;

  /** A probe copy of the prepared input that also carries the oracle's run-unit state. */
  static ProgramContext probeContext(ProgramContext ctx) {
    ProgramContext probe = copyInputContext(ctx);
    if (RUN_UNIT_STORAGE != null) {
      for (Map.Entry<String, byte[]> e : RUN_UNIT_STORAGE.entrySet()) probe.storage.put(e.getKey(), e.getValue().clone());
      probe.indexes.putAll(RUN_UNIT_INDEXES);
    }
    return probe;
  }

JAVA
s{(  public static final class DiskRunner \{)}{$probe_helpers$1} or die "helpers" unless /RUN_UNIT_STORAGE/;
s{(    for \(int run = 0; run < runs; run\+\+\) \{\n      long runSeed = HostEnv\.mix\(seed \+ run \* 0x9e3779b97f4a7c15L\);\n)}{$1      if (SEQ > 1) {
        String seqDiff = runSequence(runSeed, validOnly);
        if (seqDiff != null) {
          System.out.println("verify-java status=mismatch run=" + run + " seed=" + seed + " " + seqDiff);
          System.exit(1);
        }
        continue;
      }
} or die "loop";
s{(  public static final class DiskRunner \{)}{  static final int SEQ = System.getenv("SEQUENCE") == null ? 1 : Integer.parseInt(System.getenv("SEQUENCE"));

  private static String runSequence(long runSeed, boolean validOnly) {
    Stage0Program stage = new Stage0Program();
    CandidateProgram candidate = new CandidateProgram();
    Map<String, byte[]> stageStore = new LinkedHashMap<>();
    Map<String, byte[]> candidateStore = new LinkedHashMap<>();
    Map<String, Integer> stageIdx = new LinkedHashMap<>();
    Map<String, Integer> candidateIdx = new LinkedHashMap<>();
    HostEnv stageEnv = null;
    HostEnv candidateEnv = null;
    try {
      for (int call = 0; call < SEQ; call++) {
        long callSeed = HostEnv.mix(runSeed ^ (0x51ed2701L * (call + 1)));
        RUN_UNIT_STORAGE = stageStore;
        RUN_UNIT_INDEXES = stageIdx;
        ProgramContext stageCtx = makeContext(callSeed, validOnly);
        ProgramContext candidateCtx = copyInputContext(stageCtx);
        if (stageEnv == null) {
          stageEnv = stageCtx.env;
          candidateEnv = candidateCtx.env;
        } else {
          stageEnv.seed = callSeed;
          candidateEnv.seed = callSeed;
          stageEnv.trace.clear();
          candidateEnv.trace.clear();
          stageCtx.env = stageEnv;
          candidateCtx.env = candidateEnv;
        }
        Map<String, byte[]> initial = copyLinkage(stageCtx);
        stageCtx.storage.clear(); stageCtx.storage.putAll(stageStore);
        candidateCtx.storage.clear(); candidateCtx.storage.putAll(candidateStore);
        stageCtx.indexes.clear(); stageCtx.indexes.putAll(stageIdx);
        candidateCtx.indexes.clear(); candidateCtx.indexes.putAll(candidateIdx);
        String stageError = "";
        String candidateError = "";
        try { stage.execute(stageCtx); }
        catch (Throwable t) { stageError = t.getClass().getName() + ":" + String.valueOf(t.getMessage()); }
        try { candidate.execute(candidateCtx); }
        catch (Throwable t) { candidateError = t.getClass().getName() + ":" + String.valueOf(t.getMessage()); }
        String diff = compareContexts(stageCtx, candidateCtx, stageError, candidateError);
        if (diff != null) return "call=" + call + "\\ninitial-linkage=" + linkageHex(initial) + "\\n" + diff;
        stageStore = new LinkedHashMap<>(stageCtx.storage);
        candidateStore = new LinkedHashMap<>(candidateCtx.storage);
        stageIdx = new LinkedHashMap<>(stageCtx.indexes);
        candidateIdx = new LinkedHashMap<>(candidateCtx.indexes);
      }
      return null;
    } finally {
      RUN_UNIT_STORAGE = null;
      RUN_UNIT_INDEXES = null;
    }
  }

$1} or die "anchor";
print;
