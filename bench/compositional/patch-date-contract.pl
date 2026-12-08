undef $/; $_=<>;
s{(    fuzzLinkage\(ctx, seed, validOnly\);\n)}{$1    if (System.getenv("DATE_CONTRACT") != null) {
      long x = HostEnv.mix(seed ^ 0xda7eL);
      java.time.LocalDate d = java.time.LocalDate.of(2020, 1, 1).plusDays(Math.floorMod(x, 3653L));
      byte[] b = d.format(java.time.format.DateTimeFormatter.BASIC_ISO_DATE).getBytes(java.nio.charset.StandardCharsets.ISO_8859_1);
      System.arraycopy(b, 0, ctx.linkage.get("CTR-RULE-PARMS"), 0, 8);
    }
} or die "nomatch"; print;
