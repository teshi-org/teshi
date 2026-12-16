//! Generic ACP diagnostics trait and default implementation.

use crate::{profile::AcpAgentProfile, runtime::ResolvedRuntime};

use super::{AgentDiagnostics, DiagnosticCheck};

pub struct GenericDiagnostics;

impl AgentDiagnostics for GenericDiagnostics {
    fn diagnose(
        &self,
        _profile: &AcpAgentProfile,
        _resolved: Option<&ResolvedRuntime>,
    ) -> Vec<DiagnosticCheck> {
        Vec::new()
    }
}
