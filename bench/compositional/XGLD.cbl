       IDENTIFICATION DIVISION.
       PROGRAM-ID. XGLD.
      * Two override-GL lookups in one run unit; the second account
      * sits earlier in the chart than the first.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       COPY GLDPARM.
       PROCEDURE DIVISION.
           INITIALIZE GL-DERIVE-PARMS
           MOVE 'T' TO GLD-FUNCTION
           MOVE 'DCSH' TO GLD-TRAN-CODE
           MOVE 'C' TO GLD-DR-CR
           MOVE 'DD' TO GLD-ACCT-CATEGORY
           MOVE 'S' TO GLD-OWNERSHIP-TYPE
           MOVE '10010' TO GLD-COST-CENTER
           MOVE '2010' TO GLD-OVERRIDE-GL
           CALL 'GLDERIVE' USING GL-DERIVE-PARMS
           DISPLAY 'call1 offset=' GLD-OFFSET-GL
                   ' reason=' GLD-REASON-CODE
           MOVE '1010' TO GLD-OVERRIDE-GL
           CALL 'GLDERIVE' USING GL-DERIVE-PARMS
           DISPLAY 'call2 offset=' GLD-OFFSET-GL
                   ' reason=' GLD-REASON-CODE
           STOP RUN.
