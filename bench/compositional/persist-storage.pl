#!/usr/bin/perl
# persist-storage.pl Program.java > patched
# Generated Stage-0 code clears WORKING-STORAGE on every execute(). COBOL keeps it for the
# life of the run unit (no IS INITIAL, no CANCEL). Initialise only when storage is empty.
# A fresh ProgramContext (every non-sequential harness run) still starts from VALUE clauses.
# INDEXED BY index-names live in ExecState.indexes, also rebuilt per call; they persist in
# COBOL too, so they are saved to / restored from storage under "__IDX." keys.
undef $/; $_ = <>;
s{    ctx\.storage\.clear\(\);\n    initStorage\(st\);\n}{    if (ctx.storage.isEmpty()) initStorage(st);\n    for (java.util.Map.Entry<String, byte[]> e : ctx.storage.entrySet())\n      if (e.getKey().startsWith("__IDX.")) st.indexes.put(e.getKey().substring(6), java.nio.ByteBuffer.wrap(e.getValue()).getInt());\n} or die "persist";
s{(      runRange\(st, 0, PROC_COUNT - 1\);\n    \}\n)}{$1    for (java.util.Map.Entry<String, Integer> e : st.indexes.entrySet())\n      ctx.storage.put("__IDX." + e.getKey(), java.nio.ByteBuffer.allocate(4).putInt(e.getValue()).array());\n} or die "persist-idx";
# Serial SEARCH starts at the index's current value in COBOL; generated code restarts at 1
# (src/java.rs search codegen). Start from the (now persistent) index value instead.
s{for \(int (searchPos\d+) = 1; (\1 <= \d+ && !searchFound\d+ && !st\.stopped; \1\+\+\) \{\n(\s*)st\.setIndex\(("[^"]+"), \1\);)}{for (int $1 = Math.max(1, st.indexValue($4)); $2}g;
print;
