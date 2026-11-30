//! Host-authored `[[credentials.grants]]` evaluation (D-097).
//!
//! Config grants are policy declared in the configuration file, not durable
//! store records: they are evaluated directly at every resolve (stdio MCP
//! `env_credential_refs` injection, model profile `api_key_ref`) alongside the
//! persisted [`super::GrantStore`]. Either surface may authorize; both enforce
//! the same conjunctive filters — `server_id`, run kind, tool, workspace and
//! expiry — so a config grant takes effect without any read command
//! materializing it, and deleting one from the configuration stops authorizing
//! at the next resolve.
use super::{CredentialRef, GrantRunKind, GrantStore};
use crate::contract::BoundaryError;

/// Does one host-authored config grant apply to this invocation? Config
/// entries carry no `grant_id`; the filter shape is identical to
/// [`super::CredentialGrant::applies`] plus the `server_id` dimension that
/// binds the grant to the scope being resolved.
#[allow(clippy::too_many_arguments)]
pub fn config_grant_applies(
    grant: &super::settings::GrantConfig,
    reference: CredentialRef,
    kind: GrantRunKind,
    server_id: &str,
    tool: Option<&str>,
    workspace: Option<&str>,
    now: &str,
) -> bool {
    use std::str::FromStr as _;
    if grant.server_id != server_id {
        return false;
    }
    let Ok(grant_reference) = CredentialRef::from_str(&grant.reference) else {
        return false;
    };
    if grant_reference != reference || !grant.run_kinds.contains(&kind) {
        return false;
    }
    if let Some(expires) = &grant.expires_at
        && expires.as_str() <= now
    {
        return false;
    }
    if !grant.tools.is_empty() {
        match tool {
            Some(name) if grant.tools.contains(name) => {}
            _ => return false,
        }
    }
    if !grant.workspaces.is_empty() {
        match workspace {
            Some(id) if grant.workspaces.contains(id) => {}
            _ => return false,
        }
    }
    true
}

/// The runtime grant gate: authorized when an applicable grant exists in
/// either of the two surfaces the host controls — persisted grant records or
/// host-authored `[[credentials.grants]]` entries — each evaluated
/// conjunctively with the scope's `server_id`, the run kind, tool and
/// workspace filters and the expiry.
#[allow(clippy::too_many_arguments)]
pub fn grant_gate_allows(
    grants: &GrantStore,
    config_grants: &[super::settings::GrantConfig],
    reference: CredentialRef,
    kind: GrantRunKind,
    server_id: &str,
    tool: Option<&str>,
    workspace: Option<&str>,
) -> Result<bool, BoundaryError> {
    let now = super::now_rfc3339();
    if config_grants
        .iter()
        .any(|grant| config_grant_applies(grant, reference, kind, server_id, tool, workspace, &now))
    {
        return Ok(true);
    }
    grants.check_server(reference, kind, server_id, tool, workspace, &now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::settings::GrantConfig;

    fn reference() -> CredentialRef {
        "00000000-0000-0000-0000-000000000001".parse().unwrap()
    }

    #[test]
    fn config_grants_apply_with_the_same_conjunctive_filters() {
        let entry = GrantConfig {
            reference: reference().to_string(),
            server_id: "alpha".into(),
            workspaces: ["ws_ok".to_owned()].into_iter().collect(),
            run_kinds: [GrantRunKind::Profile].into_iter().collect(),
            tools: ["local".to_owned()].into_iter().collect(),
            expires_at: Some("2030-01-01T00:00:00Z".into()),
        };
        let now = "2029-01-01T00:00:00Z";
        assert!(config_grant_applies(
            &entry,
            reference(),
            GrantRunKind::Profile,
            "alpha",
            Some("local"),
            Some("ws_ok"),
            now
        ));
        for (kind, server, tool, workspace) in [
            (GrantRunKind::Tool, "alpha", Some("local"), Some("ws_ok")),
            (GrantRunKind::Profile, "beta", Some("local"), Some("ws_ok")),
            (GrantRunKind::Profile, "alpha", Some("other"), Some("ws_ok")),
            (
                GrantRunKind::Profile,
                "alpha",
                Some("local"),
                Some("ws_other"),
            ),
            (GrantRunKind::Profile, "alpha", Some("local"), None),
        ] {
            assert!(
                !config_grant_applies(&entry, reference(), kind, server, tool, workspace, now),
                "{kind:?}/{server}/{tool:?}/{workspace:?} unexpectedly applied"
            );
        }
        // Expired config grants stop applying.
        assert!(!config_grant_applies(
            &entry,
            reference(),
            GrantRunKind::Profile,
            "alpha",
            Some("local"),
            Some("ws_ok"),
            "2030-01-01T00:00:00Z"
        ));
        // A malformed reference never matches.
        let mut broken = entry.clone();
        broken.reference = "not-a-uuid".into();
        assert!(!config_grant_applies(
            &broken,
            reference(),
            GrantRunKind::Profile,
            "alpha",
            Some("local"),
            Some("ws_ok"),
            now
        ));
    }
}
