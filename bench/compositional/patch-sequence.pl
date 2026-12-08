#!/usr/bin/perl
# patch-sequence.pl EquivalenceHarness.java > patched
# Adds an env-gated sequential mode: SEQUENCE=K makes each run K successive CALLs against
# one persistent WORKING-STORAGE per side (oracle, candidate), as a COBOL run unit does.
# Each call gets fresh linkage from its own seed; linkage, RETURN-CODE and host trace are
# compared after every call. Requires programs patched with persist-storage (see judge.sh).
undef $/; $_ = <>;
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
    Map<String, byte[]> stageStore = new LinkedHashMap<>();
    Map<String, byte[]> candidateStore = new LinkedHashMap<>();
    for (int call = 0; call < SEQ; call++) {
      long callSeed = HostEnv.mix(runSeed ^ (0x51ed2701L * (call + 1)));
      ProgramContext stageCtx = makeContext(callSeed, validOnly);
      ProgramContext candidateCtx = copyInputContext(stageCtx);
      Map<String, byte[]> initial = copyLinkage(stageCtx);
      stageCtx.storage.clear(); stageCtx.storage.putAll(stageStore);
      candidateCtx.storage.clear(); candidateCtx.storage.putAll(candidateStore);
      String stageError = "";
      String candidateError = "";
      try { new Stage0Program().execute(stageCtx); }
      catch (Throwable t) { stageError = t.getClass().getName() + ":" + String.valueOf(t.getMessage()); }
      try { new CandidateProgram().execute(candidateCtx); }
      catch (Throwable t) { candidateError = t.getClass().getName() + ":" + String.valueOf(t.getMessage()); }
      String diff = compareContexts(stageCtx, candidateCtx, stageError, candidateError);
      if (diff != null) return "call=" + call + "\\ninitial-linkage=" + linkageHex(initial) + "\\n" + diff;
      stageStore = new LinkedHashMap<>(stageCtx.storage);
      candidateStore = new LinkedHashMap<>(candidateCtx.storage);
    }
    return null;
  }

$1} or die "anchor";
print;
