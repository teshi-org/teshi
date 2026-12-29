# Known defects

Tracked defects that are quarantined so CI can gate releases. Each entry names the
test that documents the intended contract and how to re-enable it.

## Bracketed paste on Windows ConPTY

The Windows VT path has previously displayed `secline` after a paste of
`second line` preceded by a tab. On Linux the saved file, undo and redo
were byte-exact. A literal tab in the source view moved the terminal cursor
outside the expected cell. The source view now paints one space for each tab
while retaining the original character in the document.

The Linux PTY runs `vim_bracketed_multiline_unicode_paste_is_one_history_operation`
in `crates/teshi-tui-runner/tests/requirements_vim.rs` with the other ignored
CLI acceptance tests. On Windows set `TESHI_RUN_KNOWN_DEFECT_PASTE=1` to run
the same contract. Verify both the file contents and the reopened view
before removing the Windows guard.
