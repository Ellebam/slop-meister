Changing when agents ask the operator, what they report or what blocks a delivery is no routine choice. Ask the operator.

Edit `assets/`. Run `ikarus render` to build local `dist/`. Never hand-edit output. Use `recalibrate` for docs and vault through docking.

Run every test and throwaway agent session that your task needs without asking, on both computers. When a test is red or a step gives a wrong result, find the cause, repair it in any file of this repository, run it again and name it in the report. A new run without a found cause proves nothing. If an honest search finds no cause or two repairs do not help, go to your manager, not to the operator. Never loosen a guard, change what a test expects or change stored data to get green. On Linux start a full run alone with `task test:portable`, because it waits until a place is free. `ikarus spine gate` waits too when it is a full test. Take a build lock only after that wait. Ask your manager for a place on a Mac, for joint or urgent changes and while main is broken. No run touches what it did not create, slows a running service, costs extra, gets a new login or more rights than you, or shows anything to other people.

Use `merge_method=squash` and `merge_dropped=mac:tests`. Routine steps are on. The manager may release and install the build.
