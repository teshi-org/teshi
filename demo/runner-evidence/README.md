# Command evidence

Use Python 3.9+ on PATH as `python`. From this directory, run
`teshi run command.feature --progress` or open `teshi .` and press `r`.

Select the final step. In Run Details, **All** shows a Python command, a measured count and two
assertions in order. Use `Tab` to filter by **cli** or **validation**. Select
the command, press `Enter`, then `Tab` to inspect the JSON output. Reopen
the project to inspect the same output from history.

The subprocess emits a fixed public data set. The runner writes that JSON
only to `payloads/records.json` under the directory supplied by the host.
Only the relative reference and byte count travel through stdout.
