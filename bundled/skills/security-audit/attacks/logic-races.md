# Business logic and races (CWE-840, 362, 367, 841, 799)
Look for
- Prices, totals, discounts, stock, balances or limits taken from the request instead of computed on the server.
- Check-then-write sequences on shared data (stock, seats, coupons, balances, one-time links) outside a transaction: two requests both pass the check.
- One-time actions repeatable (redeem, vote, refund, invite) and retries that charge twice (no idempotency key).
- Workflow steps skippable by calling a later route directly; status changes without checking the current status.
- Negative or huge quantities, currency mix-ups, rounding.
Core defends: `rp.db.transaction` / `rp_db_transaction` with expect guards; rate limits.
Prove: send the same redeem or checkout 10 times in parallel (watch stock and totals); send a price or total field and see if it is used; quantity `-1` and `1e9`; call step 3 without step 2.
Severity: money or stock loss: high/critical; quota bypass: medium.
