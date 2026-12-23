Changing when agents ask the operator, what they report or what blocks a delivery is no routine choice. Ask the operator.

Edit `assets/`. Run `slop render` to build local `dist/`. Never hand-edit output. Use `groom` for docs and vault through harvest.

Run every test and throwaway agent session that your task needs without asking, on both computers. When a test is red or a step gives a wrong result, find the cause, repair it in any file of this repository, run it again and name it in the report. A new run without a found cause proves nothing. If an honest search finds no cause or two repairs do not help, go to your manager, not to the operator. Never loosen a guard, change what a test expects or change stored data to get green. A full run waits for a place from your manager. No run touches what it did not create, slows a running service, costs extra, gets a new login or more rights than you, or shows anything to other people.

Use `merge_method=squash` and `merge_dropped=mac:tests`. Routine steps are on. The manager may release and install the build.
