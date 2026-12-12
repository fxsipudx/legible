/*
 * replay.c - CALL a COBOL-callable module once per case, in one run unit, the way a batch
 * step would, and print what it returned.
 *
 *   replay PROGRAM LINKLEN < cases      (COB_LIBRARY_PATH selects native COBOL or the Java shim)
 *
 * cases: one per line, `LABEL<TAB>HEX` with HEX the LINKLEN-byte USING parameter at entry.
 * output: one per case, `LABEL<TAB>RC<TAB>HEX` with HEX the parameter after the call.
 * Lines starting with '#' and blank lines are skipped. Cases run in file order; WORKING-STORAGE
 * persists between them exactly as it does between CALLs in one EOD step.
 */
#include <libcob.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int hexval(int c) {
  if (c >= '0' && c <= '9') return c - '0';
  if (c >= 'a' && c <= 'f') return c - 'a' + 10;
  if (c >= 'A' && c <= 'F') return c - 'A' + 10;
  return -1;
}

int main(int argc, char **argv) {
  if (argc != 3) {
    fprintf(stderr, "usage: replay PROGRAM LINKLEN < cases\n");
    return 2;
  }
  const char *program = argv[1];
  long linklen = strtol(argv[2], NULL, 10);
  if (linklen <= 0 || linklen > 1 << 24) {
    fprintf(stderr, "replay: bad LINKLEN %s\n", argv[2]);
    return 2;
  }
  unsigned char *block = malloc(linklen);
  size_t cap = 1 << 16;
  char *line = malloc(cap);
  cob_init(0, NULL);
  long lineno = 0;
  while (fgets(line, (int) cap, stdin)) {
    lineno++;
    size_t n = strlen(line);
    while (n == cap - 1 && line[n - 1] != '\n') {
      cap *= 2;
      line = realloc(line, cap);
      if (!fgets(line + n, (int) (cap - n), stdin)) break;
      n = strlen(line);
    }
    while (n && (line[n - 1] == '\n' || line[n - 1] == '\r')) line[--n] = 0;
    if (!n || line[0] == '#') continue;
    char *tab = strchr(line, '\t');
    if (!tab) {
      fprintf(stderr, "replay: line %ld: expected LABEL<TAB>HEX\n", lineno);
      return 2;
    }
    *tab = 0;
    const char *hex = tab + 1;
    if ((long) strlen(hex) != 2 * linklen) {
      fprintf(stderr, "replay: line %ld (%s): %zu hex digits, expected %ld\n", lineno, line,
              strlen(hex), 2 * linklen);
      return 2;
    }
    for (long i = 0; i < linklen; i++) {
      int hi = hexval(hex[2 * i]), lo = hexval(hex[2 * i + 1]);
      if (hi < 0 || lo < 0) {
        fprintf(stderr, "replay: line %ld (%s): bad hex\n", lineno, line);
        return 2;
      }
      block[i] = (unsigned char) (hi << 4 | lo);
    }
    void *args[1] = {block};
    int rc = cob_call(program, 1, args);
    printf("%s\t%d\t", line, rc);
    for (long i = 0; i < linklen; i++) printf("%02x", block[i]);
    putchar('\n');
    fflush(stdout);
  }
  cob_tidy();
  return 0;
}
