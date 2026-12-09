       IDENTIFICATION DIVISION.
       PROGRAM-ID. XCALL.
      * Two customers in one run, as CTRSCAN does. Customer A: 2 branches.
      * Customer B: 1 branch. B's multi-branch flag must be N.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       COPY CTRPARM.
       PROCEDURE DIVISION.
           INITIALIZE CTR-RULE-PARMS
           MOVE 20260930 TO CTP-BUSINESS-DATE
           MOVE 2 TO CTP-ITEM-COUNT
           MOVE 'ACCT00000001' TO CTP-ITEM-ACCT(1)
           MOVE 'C' TO CTP-ITEM-DR-CR(1)
           MOVE 6000.00 TO CTP-ITEM-AMOUNT(1)
           MOVE 'BR001' TO CTP-ITEM-BRANCH(1)
           MOVE 'ACCT00000002' TO CTP-ITEM-ACCT(2)
           MOVE 'C' TO CTP-ITEM-DR-CR(2)
           MOVE 5500.00 TO CTP-ITEM-AMOUNT(2)
           MOVE 'BR002' TO CTP-ITEM-BRANCH(2)
           CALL 'CTRRULE' USING CTR-RULE-PARMS
           DISPLAY 'A multi-branch=' CTP-MULTI-BRANCH-FLAG
           INITIALIZE CTR-RULE-PARMS
           MOVE 20260930 TO CTP-BUSINESS-DATE
           MOVE 1 TO CTP-ITEM-COUNT
           MOVE 'ACCT00000009' TO CTP-ITEM-ACCT(1)
           MOVE 'C' TO CTP-ITEM-DR-CR(1)
           MOVE 12000.00 TO CTP-ITEM-AMOUNT(1)
           MOVE 'BR003' TO CTP-ITEM-BRANCH(1)
           CALL 'CTRRULE' USING CTR-RULE-PARMS
           DISPLAY 'B multi-branch=' CTP-MULTI-BRANCH-FLAG
                   ' ctr=' CTP-CTR-REQUIRED
           STOP RUN.
