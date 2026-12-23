# Lessons

- Size research, verdicts and defaults for every user and hardware tier; a contributor's own machine is only a test bench.
- Tests and audits that create temporary homes link one read-only copy of the program instead of copying it, delete each home when its test ends, and stop above 500 MB in total; copies in 834 homes once took 102 GB.
- Without a record, only an entry exactly as a release wrote it is ours; "no record" never means "ours", and owning a folder does not make every file in it safe to overwrite.
- Code that deletes a path checks for links at every level, the owned folder itself included.
- Find comments and entries in a settings file from parsed positions, never by searching the text.
- Test the code that quotes a command together with the code that recognises it, with spaces and apostrophes in the path.
- Test install and uninstall with random command sequences against a separate model, with programs named exactly like the released ones and stand-ins that rewrite files as the real tools do.
- A dry run makes the same checks as the real run.
- A build folder that is reused also carries finished programs; delete them, or a test can run old code.
- Give `git check-ignore` only paths of that repository; one path inside a submodule fails the whole call.
- A test that expects a number of workers passes an explicit limit or a simulated machine.
