# Red-gate recovery

This applies after merge step 4 finds a red main gate.

Report it immediately and arrange an immediate fix or an operator-ordered revert. Do not continue to another merge on a known red base.

After a red gate, resume only when the original commit's configured gate passes on a rerun, or when a later direct operator message names the repair or revert commit on main and its successful configured gate as this task's recovery proof. Verify the named main commit and gate before accepting that exception. A direct operator order to finalize a repair or revert PR for a named red run also counts as this task's recovery proof. Verify the named PR, its merge commit on the base branch and that commit's successful configured gate or unchanged-tree proof of [merge step 4](SKILL.md#4-verify-the-merge-and-its-integration-check). Report both the original red run and the accepted recovery proof. Never infer recovery authority from a kickoff, issue body, notes or another commit's green run. A finalize order naming no red run gives no recovery authority.
