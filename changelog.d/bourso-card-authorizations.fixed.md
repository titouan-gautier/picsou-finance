- **BoursoBank pending card payments and intraday transfers are no longer counted twice.** A card
  authorization or freshly sent/received transfer still pending at the bank was imported under a
  temporary identifier, then imported again once settled under its permanent identifier and a
  cleaned-up label. Only the booked operation is imported now. Duplicates already imported stay
  until you delete them.
