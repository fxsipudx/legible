undef $/; $_=<>;
s{(    if \(System\.getenv\("DATE_CONTRACT"\) != null\) \{)}{    if (System.getenv("AMOUNT_CONTRACT") != null) {
      byte[] p = ctx.linkage.get("CTR-RULE-PARMS");
      String[] real = {"50.00","5500.00","6000.00","8400.00","8600.00","45000.00","250000.00","10000.00","10000.01","200.00","600.00"};
      long y = HostEnv.mix(seed ^ 0xa11L);
      int n = 1 + (int) Math.floorMod(y, 4L);
      CobolRuntime.writeDisplayDecimal(p, 21, 3, 0, false, false, false, java.math.BigDecimal.valueOf(n), false);
      for (int i = 0; i < n; i++) {
        y = HostEnv.mix(y);
        int base = 24 + i * 26;
        p[base + 12] = (byte) ((y & 1) == 0 ? 'C' : 'D');
        CobolRuntime.writeComp3(p, base + 13, 8, 15, 2, true, new java.math.BigDecimal(real[(int) Math.floorMod(y >>> 8, (long) real.length)]), false);
      }
    }
$1} or die "nomatch3"; print;
