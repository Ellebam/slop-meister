# Release script

The script reads the change notes on release day and stops at a note that it cannot read. Since May a note has exactly three lines.

1. `kind: fix` or `kind: feature`
2. `area: ` and the name of the source file without its ending
3. `text: ` and one sentence that ends with a full stop

Notes of closed releases keep the form they had.
