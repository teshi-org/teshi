# Command evidence

Use Python 3.9+ on PATH as `python`. From this directory, run
`teshi run command.feature --progress` or open `teshi .` and press `r`.

Select the final step. The command card shows the exit code and checks
together. The runner links its validation on the Then step to the command
on the When step with `parent_id="command"`. In Run Details, select
**Standard output** with `j/k` and press `Space` for a highlighted preview.
Press `Enter` for the full JSON, then `Tab` to cycle through the other sections.
Reopen the project to inspect the same card from history.

The subprocess emits a fixed public data set. The runner writes that JSON
only to `payloads/records.json` under the directory supplied by the host.
Only the relative reference and byte count travel through stdout.
