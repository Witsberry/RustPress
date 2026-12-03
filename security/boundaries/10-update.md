# 10 Update mechanism → signed binary replacement
Trust: GitHub, the network and the download are untrusted; only the release key is trusted.
Files: `src/update.rs`, socket handover in `src/server.rs`.
Invariants (must hold; a failing one is a finding)
- `SHA256SUMS.txt` verified with the Ed25519 release key before any hash is trusted; the binary checked against it.
- Test run of the new binary before swap; swap by rename in the same folder.
- Only admins (`update_core`) start an update, with nonce; no downgrade (`is_newer`, signed version checked).
- Handover passes only the listening socket.
Attacks: unsigned or mismatched sums, downgrade to a vulnerable signed release, race replacing the temp file before rename, update triggered by CSRF, partial write leaving a broken binary.
Test: `update.rs` signature tests with a wrong key and altered sums.
