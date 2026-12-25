//! Re-exported persistent session and sidebar models from `teshi-agent-runtime`.

pub use teshi_agent_runtime::session::{
    GlobalSidebarState, PendingAcpWorkspaceTab, PersistedCompletion, Session,
    SidebarUnassignedState, SidebarWorkspaceState,
};

/// Whether a session directory override is active.
///
/// Production honors `TESHI_SESSION_DIR`. Unit tests only count the
/// thread-local session directory so parallel tests never touch live
/// conversations via a process-wide environment variable.
pub(crate) fn has_session_dir_override() -> bool {
    #[cfg(test)]
    {
        teshi_agent_runtime::session::has_thread_local_session_dir_override()
    }
    #[cfg(not(test))]
    {
        teshi_agent_runtime::session::has_session_dir_override()
    }
}

#[cfg(test)]
pub(crate) fn with_temp_session_dir<R>(f: impl FnOnce(&std::path::Path) -> R) -> R {
    let temp = tempfile::tempdir().unwrap();
    teshi_agent_runtime::session::with_session_dir_override(temp.path().to_path_buf(), f)
}
