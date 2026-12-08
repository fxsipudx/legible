#!/usr/bin/perl
# persist-storage.pl Program.java > patched
# Generated Stage-0 code clears WORKING-STORAGE on every execute(). COBOL keeps it for the
# life of the run unit (no IS INITIAL, no CANCEL). Initialise only when storage is empty.
# A fresh ProgramContext (every non-sequential harness run) still starts from VALUE clauses.
undef $/; $_ = <>;
s{    ctx\.storage\.clear\(\);\n    initStorage\(st\);\n}{    if (ctx.storage.isEmpty()) initStorage(st);\n} or die "persist";
print;
