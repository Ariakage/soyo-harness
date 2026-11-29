//! Permission rule evaluation. A decision does not itself execute a tool or
//! grant a persistent approval; dispatch must recheck the current context.

use crate::{
    boundary::ToolContext,
    contract::{BoundaryError, ErrorInfo, PermissionMode, ToolCall, WorkMode},
    tools::{
        exec::{ExecGate, ExecPlan},
        read::ReadGate,
        write::WriteGate,
    },
};
use globset::{GlobBuilder, GlobMatcher};
use serde::Deserialize;
use std::{
    path::{Component, Path, PathBuf},
    sync::Arc,
};

fn failure(code: &str, message: impl Into<String>) -> BoundaryError {
    BoundaryError(
        ErrorInfo {
            code: code.into(),
            message: message.into(),
        },
        None,
        None,
    )
}

/// One of the rule or human/model decision paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Ask,
    Deny,
    ModelReview,
}
/// A decision together with its reason for display or audit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyDecision {
    pub decision: Decision,
    pub reason: &'static str,
}
fn decision(decision: Decision, reason: &'static str) -> PolicyDecision {
    PolicyDecision { decision, reason }
}

/// Repository control data is never a model-facing file target. A `.git`
/// directory or a worktree's `.git` pointer file can host configuration and
/// hooks that later execute outside the sandbox during ordinary Git use, so
/// the boundary holds in every permission mode including bypass.
pub(crate) fn is_repository_control_path(path: &Path) -> bool {
    path.components()
        .any(|component| matches!(component, Component::Normal(name) if name == ".git"))
}

pub(crate) fn has_exec_environment_override(arguments: &serde_json::Value) -> bool {
    arguments
        .get("env")
        .is_some_and(|env| env.as_object().is_none_or(|values| !values.is_empty()))
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Effect {
    Allow,
    Ask,
    Deny,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleConfig {
    effect: Effect,
    tool: Option<String>,
    path_glob: Option<String>,
    executable: Option<PathBuf>,
    args_prefix: Option<Vec<String>>,
}
/// TOML permission fragment. Unknown fields and unsupported rules are errors.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PermissionConfig {
    #[serde(default)]
    pub additional_roots: Vec<PathBuf>,
    #[serde(default)]
    rules: Vec<RuleConfig>,
}
impl PermissionConfig {
    /// Parse the content of the `[permissions]` table, not an entire config file.
    pub fn from_toml(text: &str) -> Result<Self, BoundaryError> {
        toml::from_str(text).map_err(|e| failure("invalid_config", e.to_string()))
    }
}
#[derive(Clone)]
struct Rule {
    config: RuleConfig,
    normalized_glob: Option<String>,
    path: Option<GlobMatcher>,
}

/// A verified operation, constructed from a tool name and resolved paths.
#[derive(Debug, Clone)]
pub struct Operation {
    tool: String,
    target: Target,
}
#[derive(Debug, Clone)]
enum Target {
    File(PathBuf),
    Managed {
        paths: Vec<PathBuf>,
        binding: String,
        read_only: bool,
        independent_review: bool,
        review: serde_json::Value,
    },
    Exec {
        cwd: PathBuf,
        executable: PathBuf,
        invoked_executable: String,
        args: Vec<String>,
        environment_digest: String,
        analysis: Arc<crate::command_analysis::CommandAnalysis>,
        host_scope: Option<serde_json::Value>,
    },
    Input,
    BackgroundControl,
    Metadata,
    Builtin(crate::registry::OperationDescriptor),
    External(crate::registry::OperationDescriptor),
}
impl Operation {
    /// Native adapters supply resolved catalog/store targets. This capability
    /// never expands the roots available to generic file tools.
    pub(crate) fn managed(
        tool: &str,
        paths: Vec<PathBuf>,
        binding: String,
        read_only: bool,
        review: serde_json::Value,
    ) -> Result<Self, BoundaryError> {
        if !crate::registry::is_managed_tool(tool)
            || paths.len() > 1024
            || paths.iter().any(|path| !path.is_absolute())
            || binding.is_empty()
            || binding.len() > 128
        {
            return Err(failure("invalid_args", "Invalid host-managed operation"));
        }
        Ok(Self {
            tool: tool.into(),
            target: Target::Managed {
                paths,
                binding,
                read_only,
                review,
                independent_review: crate::registry::managed_requires_independent_review(tool),
            },
        })
    }
    pub(crate) fn file_target(&self) -> Option<&Path> {
        match &self.target {
            Target::File(path) => Some(path),
            _ => None,
        }
    }
    /// Construct an external operation from a host-owned registry snapshot.
    pub fn external(
        descriptor: &crate::registry::OperationDescriptor,
    ) -> Result<Self, BoundaryError> {
        use crate::registry::{ToolEffect, ToolSource};
        if !crate::registry::valid_external_name(&descriptor.name)
            || !matches!(descriptor.source, ToolSource::Mcp { .. })
            || !matches!(
                descriptor.effect,
                ToolEffect::ExternalReadOnly | ToolEffect::ExternalUnknown
            )
        {
            return Err(failure(
                "invalid_args",
                "invalid external operation identity",
            ));
        }
        Ok(Self {
            tool: descriptor.name.clone(),
            target: Target::External(descriptor.clone()),
        })
    }
    /// Construct either a trusted host built-in or an MCP adapter operation
    /// from the registry snapshot bound into its approval.
    pub fn registered(
        descriptor: &crate::registry::OperationDescriptor,
    ) -> Result<Self, BoundaryError> {
        use crate::registry::{ToolEffect, ToolSource};
        match &descriptor.source {
            ToolSource::Mcp { .. } => Self::external(descriptor),
            ToolSource::Builtin => {
                if crate::registry::builtin_effect(&descriptor.name) != Some(descriptor.effect)
                    || !matches!(
                        descriptor.effect,
                        ToolEffect::WebRead
                            | ToolEffect::BrowserRead
                            | ToolEffect::BrowserWrite
                            | ToolEffect::ExternalReadOnly
                            | ToolEffect::ExternalUnknown
                    )
                {
                    return Err(failure(
                        "invalid_args",
                        "invalid built-in operation identity",
                    ));
                }
                Ok(Self {
                    tool: descriptor.name.clone(),
                    target: Target::Builtin(descriptor.clone()),
                })
            }
        }
    }
    /// Construct a file operation. Existing targets and existing parents of new
    /// targets are canonicalized. This reads filesystem metadata, not content.
    pub fn file(workspace: &Path, tool: &str, path: &Path) -> Result<Self, BoundaryError> {
        if !crate::registry::is_local_file_tool(tool) {
            return Err(failure("invalid_args", "unknown file tool"));
        }
        Ok(Self {
            tool: tool.into(),
            target: Target::File(normalize_target(workspace, path)?),
        })
    }
    /// Construct a command operation from a previously resolved plan.
    pub fn exec(plan: &ExecPlan) -> Result<Self, BoundaryError> {
        Self::exec_with_environment_keys(plan, &[])
    }
    /// Include host-selected environment names in review facts. Actual values
    /// remain bound by the prepared digest and are never supplied to analysis.
    pub fn exec_with_environment_keys(
        plan: &ExecPlan,
        environment_keys: &[String],
    ) -> Result<Self, BoundaryError> {
        let cwd =
            std::fs::canonicalize(&plan.cwd).map_err(|e| failure("invalid_path", e.to_string()))?;
        let invoked = plan
            .argv
            .first()
            .ok_or_else(|| failure("invalid_args", "empty argv"))?;
        let exe =
            std::fs::canonicalize(invoked).map_err(|e| failure("invalid_path", e.to_string()))?;
        if !Path::new(invoked).is_absolute() || !cwd.is_dir() {
            return Err(failure(
                "invalid_args",
                "command must have absolute executable and directory cwd",
            ));
        }
        let executable = exe
            .to_str()
            .ok_or_else(|| failure("invalid_path", "executable path is not UTF-8"))?;
        let argv: Vec<String> = std::iter::once(executable.to_owned())
            .chain(plan.argv[1..].iter().cloned())
            .collect();
        let analysis = crate::command_analysis::analyze(
            crate::command_analysis::CommandInput {
                argv: &argv,
                cwd: &cwd,
                environment_digest: &plan.environment_digest,
                environment_keys,
            },
            crate::command_analysis::AnalysisLimits::default(),
        );
        Ok(Self {
            tool: "exec".into(),
            target: Target::Exec {
                cwd,
                executable: exe,
                invoked_executable: invoked.clone(),
                args: plan.argv[1..].to_vec(),
                environment_digest: plan.environment_digest.clone(),
                analysis: Arc::new(analysis),
                host_scope: None,
            },
        })
    }
    /// Bind a native, host-verified plugin launch to its capability provenance.
    pub(crate) fn plugin_exec(
        plan: &ExecPlan,
        keys: &[String],
        binding: serde_json::Value,
    ) -> Result<Self, BoundaryError> {
        if !binding.is_object()
            || serde_json::to_vec(&binding)
                .map_err(|_| failure("invalid_args", "Plugin execution scope cannot be encoded"))?
                .len()
                > 128 * 1024
        {
            return Err(failure("invalid_args", "Plugin execution scope is invalid"));
        }
        let mut operation = Self::exec_with_environment_keys(plan, keys)?;
        if let Target::Exec { host_scope, .. } = &mut operation.target {
            *host_scope = Some(binding);
        }
        Ok(operation)
    }
    pub(crate) fn bind_host_scope(
        &mut self,
        binding: serde_json::Value,
    ) -> Result<(), BoundaryError> {
        if !binding.is_object()
            || serde_json::to_vec(&binding)
                .map_err(|_| failure("invalid_args", "Host execution scope cannot be encoded"))?
                .len()
                > 128 * 1024
        {
            return Err(failure("invalid_args", "Host execution scope is invalid"));
        }
        let Target::Exec { host_scope, .. } = &mut self.target else {
            return Err(failure(
                "invalid_args",
                "Host execution scope requires an exec operation",
            ));
        };
        *host_scope = Some(binding);
        Ok(())
    }
    pub(crate) fn bind_plugin_input(
        &mut self,
        payload_sha256: &str,
        data: serde_json::Value,
    ) -> Result<(), BoundaryError> {
        if payload_sha256.len() != 64
            || !payload_sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(failure("invalid_args", "Plugin input digest is invalid"));
        }
        let Target::Exec {
            host_scope: Some(scope),
            ..
        } = &mut self.target
        else {
            return Err(failure(
                "invalid_args",
                "Plugin input has no host execution scope",
            ));
        };
        let scope = scope
            .as_object_mut()
            .ok_or_else(|| failure("invalid_args", "Plugin execution scope is invalid"))?;
        scope.insert(
            "input".into(),
            serde_json::json!({"sha256":payload_sha256,"data":data}),
        );
        if serde_json::to_vec(scope)
            .map_err(|_| failure("invalid_args", "Plugin input scope cannot be encoded"))?
            .len()
            > 128 * 1024
        {
            return Err(failure(
                "invalid_args",
                "Plugin input scope exceeds its limit",
            ));
        }
        Ok(())
    }
    /// Tool name associated with this normalized operation.
    pub fn tool_name(&self) -> &str {
        &self.tool
    }

    /// Replace target fields in model-supplied arguments with normalized data.
    /// Other argument fields remain untrusted data and must not be instructions.
    pub fn normalized_arguments(
        &self,
        mut args: serde_json::Value,
    ) -> Result<serde_json::Value, BoundaryError> {
        let map = args
            .as_object_mut()
            .ok_or_else(|| failure("invalid_args", "tool arguments must be an object"))?;
        match &self.target {
            Target::File(path) => {
                map.insert(
                    "path".into(),
                    serde_json::to_value(path)
                        .map_err(|e| failure("invalid_path", e.to_string()))?,
                );
            }
            Target::Exec {
                cwd,
                executable,
                invoked_executable,
                args,
                environment_digest,
                analysis,
                host_scope,
            } => {
                if let Some(scope) = host_scope {
                    if map.contains_key("__soyo_plugin_scope")
                        || map.contains_key("__saya_plugin_scope")
                    {
                        return Err(failure("invalid_args", "Reserved plugin execution scope"));
                    }
                    map.insert("__soyo_plugin_scope".into(), scope.clone());
                }
                let executable = executable
                    .to_str()
                    .ok_or_else(|| failure("invalid_path", "executable path is not UTF-8"))?;
                let argv: Vec<_> = std::iter::once(executable.to_owned())
                    .chain(args.iter().cloned())
                    .collect();
                map.insert(
                    "environment_digest".into(),
                    serde_json::Value::String(environment_digest.clone()),
                );
                map.insert(
                    "cwd".into(),
                    serde_json::to_value(cwd)
                        .map_err(|e| failure("invalid_path", e.to_string()))?,
                );
                map.insert(
                    "argv".into(),
                    serde_json::to_value(argv)
                        .map_err(|e| failure("invalid_args", e.to_string()))?,
                );
                // Binding excludes time-dependent parse progress. The complete
                // argv/cwd/environment identity is already included above.
                map.insert(
                    "__soyo_command_analysis".into(),
                    serde_json::json!({
                        "schema_version": analysis.schema_version,
                        "analyzer_version": analysis.analyzer_version,
                        "limits": analysis.limits,
                        "invoked_executable": invoked_executable,
                    }),
                );
            }
            Target::Managed {
                paths,
                binding,
                read_only,
                review,
                ..
            } => {
                if map.contains_key("__soyo_managed") || map.contains_key("__saya_managed") {
                    return Err(failure("invalid_args", "Reserved managed operation field"));
                }
                let visible_paths = if self.tool.starts_with("memory_") {
                    use sha2::{Digest, Sha256};
                    serde_json::json!({"count":paths.len(),"path_digests":paths.iter().map(|path|Sha256::digest(path.as_os_str().as_encoded_bytes()).iter().map(|byte|format!("{byte:02x}")).collect::<String>()).collect::<Vec<_>>()})
                } else {
                    serde_json::json!(paths)
                };
                map.insert("__soyo_managed".into(), serde_json::json!({"paths":visible_paths,"binding":binding,"read_only":read_only,"review":review}));
            }
            Target::External(descriptor) => {
                if map.contains_key("__soyo_operation") || map.contains_key("__saya_operation") {
                    return Err(failure("invalid_args", "reserved external operation field"));
                }
                map.insert(
                    "__soyo_operation".into(),
                    serde_json::to_value(descriptor).map_err(|_| {
                        failure("invalid_args", "invalid external operation identity")
                    })?,
                );
            }
            Target::Builtin(descriptor) => {
                if map.contains_key("__soyo_operation") || map.contains_key("__saya_operation") {
                    return Err(failure("invalid_args", "reserved built-in operation field"));
                }
                map.insert(
                    "__soyo_operation".into(),
                    serde_json::to_value(descriptor).map_err(|_| {
                        failure("invalid_args", "invalid built-in operation identity")
                    })?,
                );
            }
            Target::Input | Target::BackgroundControl | Target::Metadata => {}
        }
        args.sort_all_objects();
        Ok(args)
    }

    /// Add bounded static facts to the independent review's untrusted data.
    /// Parse completeness and risk facts never grant execution permission.
    pub fn review_arguments(
        &self,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, BoundaryError> {
        let mut args = self.normalized_arguments(args)?;
        if let Target::Exec { analysis, .. } = &self.target {
            args.as_object_mut()
                .ok_or_else(|| failure("invalid_args", "tool arguments must be an object"))?
                .insert(
                    "__soyo_command_facts".into(),
                    serde_json::to_value(analysis.as_ref()).map_err(|_| {
                        failure("invalid_args", "command analysis cannot be encoded")
                    })?,
                );
        }
        Ok(args)
    }

    /// Return the normalized command identity when this is an exec operation.
    pub fn command_identity(&self) -> Option<(Vec<String>, PathBuf)> {
        match &self.target {
            Target::Exec {
                cwd,
                executable,
                args,
                ..
            } => {
                let executable = executable.to_str()?;
                Some((
                    std::iter::once(executable.to_owned())
                        .chain(args.iter().cloned())
                        .collect(),
                    cwd.clone(),
                ))
            }
            _ => None,
        }
    }

    /// Construct the user input control operation.
    pub fn ask_user() -> Self {
        Self {
            tool: "ask_user".into(),
            target: Target::Input,
        }
    }
    /// Construct the experimental JS REPL operation. The approval binds the
    /// exact script and timeout arguments; every tool call the script issues
    /// later is authorized independently through the normal dispatch path.
    pub fn js_repl() -> Self {
        Self {
            tool: "js_repl".into(),
            target: Target::Metadata,
        }
    }
    /// Construct a session metadata update with no workspace target.
    pub fn todo_write() -> Self {
        Self {
            tool: "todo_write".into(),
            target: Target::Metadata,
        }
    }
    /// Read retained output owned by the current session.
    pub fn output_query(tool: &str) -> Result<Self, BoundaryError> {
        if !matches!(tool, "output_read" | "output_search") {
            return Err(failure("invalid_args", "Unsupported output query"));
        }
        Ok(Self {
            tool: tool.into(),
            target: Target::Metadata,
        })
    }
    /// Search or describe deferred external MCP tool schemas in the registry.
    pub fn tool_discovery(tool: &str) -> Result<Self, BoundaryError> {
        if !matches!(tool, "tool_search" | "tool_describe") {
            return Err(failure("invalid_args", "Unsupported tool discovery query"));
        }
        Ok(Self {
            tool: tool.into(),
            target: Target::Metadata,
        })
    }
    /// Construct a model-facing background status or cancellation operation.
    pub fn background_control(tool: &str) -> Result<Self, BoundaryError> {
        if !matches!(tool, "background_status" | "background_cancel") {
            return Err(failure("invalid_args", "unsupported background control"));
        }
        Ok(Self {
            tool: tool.into(),
            target: Target::BackgroundControl,
        })
    }
    /// Construct a subagent lifecycle or inspection control operation.
    pub fn subagent_control(tool: &str) -> Result<Self, BoundaryError> {
        if !matches!(
            tool,
            "subagent_spawn"
                | "subagent_status"
                | "subagent_wait"
                | "subagent_message"
                | "subagent_cancel"
                | "subagent_diff"
        ) {
            return Err(failure("invalid_args", "unsupported subagent control"));
        }
        Ok(Self {
            tool: tool.into(),
            target: Target::BackgroundControl,
        })
    }
    /// Construct a conflict-checked merge operation into parent workspace paths.
    pub fn subagent_merge(
        paths: Vec<PathBuf>,
        binding: String,
        review: serde_json::Value,
    ) -> Result<Self, BoundaryError> {
        if paths.is_empty() {
            return Err(failure(
                "invalid_args",
                "subagent_merge requires at least one target path",
            ));
        }
        Self::managed("subagent_merge", paths, binding, false, review)
    }

    pub fn code_intel(
        tool: &str,
        paths: Vec<PathBuf>,
        binding: String,
        review: serde_json::Value,
    ) -> Result<Self, BoundaryError> {
        if !crate::code_intel::is_code_intel_tool(tool) || paths.is_empty() {
            return Err(failure(
                "invalid_args",
                "Invalid code intelligence operation",
            ));
        }
        Self::managed(tool, paths, binding, true, review)
    }
}
fn normalize_target(workspace: &Path, path: &Path) -> Result<PathBuf, BoundaryError> {
    let input = if path.is_absolute() {
        path.to_path_buf()
    } else {
        workspace.join(path)
    };
    match std::fs::canonicalize(&input) {
        Ok(path) => Ok(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // A dangling symlink is not a new file and cannot be normalized by
            // resolving only its parent.
            if std::fs::symlink_metadata(&input).is_ok() {
                return Err(failure("invalid_path", "target is a dangling symlink"));
            }
            let name = input
                .file_name()
                .ok_or_else(|| failure("invalid_path", "target has no filename"))?;
            let parent = input
                .parent()
                .ok_or_else(|| failure("invalid_path", "target has no parent"))?;
            Ok(std::fs::canonicalize(parent)
                .map_err(|e| failure("invalid_path", e.to_string()))?
                .join(name))
        }
        Err(e) => Err(failure("invalid_path", e.to_string())),
    }
}

fn normalize_glob(pattern: &str) -> Result<String, BoundaryError> {
    let mut literal = String::new();
    let mut component_start = 0;
    let mut suffix = "";
    let mut characters = pattern.char_indices();
    while let Some((offset, character)) = characters.next() {
        let escaped = character == '\\';
        let (offset, character) = if escaped {
            characters
                .next()
                .ok_or_else(|| failure("invalid_config", "unfinished glob escape"))?
        } else {
            (offset, character)
        };
        if !escaped && matches!(character, '*' | '?' | '[' | '{') {
            literal.truncate(literal.rfind('/').map_or(0, |index| index + 1));
            suffix = &pattern[component_start..];
            break;
        }
        literal.push(character);
        if character == '/' {
            component_start = offset + 1;
        }
    }
    if Path::new(pattern)
        .components()
        .chain(Path::new(&literal).components())
        .any(|component| component == std::path::Component::ParentDir)
    {
        return Err(failure(
            "invalid_config",
            "path_glob must not contain parent components",
        ));
    }
    let mut prefix = PathBuf::from(literal);
    let mut missing = Vec::new();
    let mut resolved = loop {
        match std::fs::canonicalize(&prefix) {
            Ok(path) => break path,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if std::fs::symlink_metadata(&prefix).is_ok() {
                    return Err(failure(
                        "invalid_config",
                        "path_glob has a dangling symlink prefix",
                    ));
                }
                let name = prefix
                    .file_name()
                    .ok_or_else(|| failure("invalid_config", "invalid glob prefix"))?;
                missing.push(name.to_owned());
                prefix.pop();
            }
            Err(error) => return Err(failure("invalid_config", error.to_string())),
        }
    };
    for component in missing.into_iter().rev() {
        resolved.push(component);
    }
    let resolved = resolved
        .to_str()
        .ok_or_else(|| failure("invalid_config", "glob prefix must be UTF-8"))?;
    let escaped = globset::escape(resolved).replace('\\', "\\\\");
    Ok(if suffix.is_empty() {
        escaped
    } else {
        format!("{}/{}", escaped.trim_end_matches('/'), suffix)
    })
}

/// Immutable compiled rule set. Roots and rule paths are resolved before use.
pub struct Policy {
    workspace: PathBuf,
    roots: Vec<PathBuf>,
    rules: Vec<Rule>,
    host_protected: std::sync::RwLock<Vec<PathBuf>>,
    enforce_roots_in_bypass: bool,
}
impl Policy {
    /// Compile explicit rules. The workspace and each additional root must exist.
    pub fn new(workspace: &Path, config: PermissionConfig) -> Result<Self, BoundaryError> {
        let workspace = std::fs::canonicalize(workspace)
            .map_err(|e| failure("invalid_config", e.to_string()))?;
        if !workspace.is_dir() {
            return Err(failure("invalid_config", "workspace must be a directory"));
        }
        let mut roots = vec![workspace.clone()];
        for root in config.additional_roots {
            let root = std::fs::canonicalize(root)
                .map_err(|e| failure("invalid_config", e.to_string()))?;
            if !root.is_dir() {
                return Err(failure(
                    "invalid_config",
                    "additional root must be a directory",
                ));
            }
            roots.push(root);
        }
        let mut rules = Vec::new();
        for mut rule in config.rules {
            if let Some(tool) = &rule.tool {
                if !crate::registry::is_known_rule_tool(tool)
                    && !crate::registry::valid_external_name(tool)
                {
                    return Err(failure("invalid_config", "unknown rule tool"));
                }
                if tool != "exec" && (rule.executable.is_some() || rule.args_prefix.is_some()) {
                    return Err(failure(
                        "invalid_config",
                        "executable and args_prefix require exec",
                    ));
                }
            }
            if rule.executable.as_ref().is_some_and(|p| !p.is_absolute()) {
                return Err(failure(
                    "invalid_config",
                    "rule executable must be absolute",
                ));
            }
            if let Some(executable) = &mut rule.executable {
                *executable = std::fs::canonicalize(&*executable)
                    .map_err(|e| failure("invalid_config", e.to_string()))?;
            }
            let (normalized_glob, path) = match &rule.path_glob {
                Some(pattern) if Path::new(pattern).is_absolute() => {
                    let norm = normalize_glob(pattern)?;
                    let matcher = GlobBuilder::new(&norm)
                        .literal_separator(true)
                        .build()
                        .map_err(|e| failure("invalid_config", e.to_string()))?
                        .compile_matcher();
                    (Some(norm), Some(matcher))
                }
                Some(_) => return Err(failure("invalid_config", "path_glob must be absolute")),
                None => (None, None),
            };
            rules.push(Rule {
                config: rule,
                normalized_glob,
                path,
            });
        }
        Ok(Self {
            workspace,
            roots,
            rules,
            host_protected: std::sync::RwLock::new(Vec::new()),
            enforce_roots_in_bypass: false,
        })
    }
    pub fn workspace(&self) -> &Path {
        &self.workspace
    }
    /// Path roots this policy authorizes, in the same order used for derived
    /// child policies.
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Host paths every run under this policy must treat as protected.
    pub fn protected_paths(&self) -> Result<Vec<PathBuf>, BoundaryError> {
        self.host_protected
            .read()
            .map(|guard| guard.clone())
            .map_err(|_| failure("permission_error", "Protected resource lock failed"))
    }
    /// Derive a strictly non-escalating policy for a child subagent.
    ///
    /// Rules targeting paths inside the parent workspace are duplicated onto
    /// `child_workspace` so parent `deny`/`ask` rules cannot be bypassed inside
    /// an isolated worktree. Isolated subagents and narrowed `allowed_rel_paths`
    /// also enforce root containment under `PermissionMode::Bypass`.
    pub fn derive_for_subagent(
        &self,
        child_workspace: &Path,
        isolated: bool,
        allowed_rel_paths: &[PathBuf],
        extra_protected: &[PathBuf],
    ) -> Result<Self, BoundaryError> {
        let child_ws = std::fs::canonicalize(child_workspace)
            .map_err(|e| failure("invalid_path", e.to_string()))?;
        if !child_ws.is_dir() {
            return Err(failure(
                "invalid_path",
                "child workspace must be a directory",
            ));
        }
        let mut protected = self.protected_paths()?;
        for path in extra_protected {
            protected.push(crate::execution::normalize_path(path)?);
        }
        protected.sort();
        protected.dedup();

        // Remap the parent's roots into the child workspace. A child can never
        // receive a wider root set than its parent had, so multi-level
        // delegation narrows monotonically down the chain.
        let mut parent_mapped_roots: Vec<PathBuf> = Vec::new();
        for root in &self.roots {
            let mapped = if *root == self.workspace {
                child_ws.clone()
            } else if let Ok(rel) = root.strip_prefix(&self.workspace) {
                crate::config::canonicalize_deepest(&child_ws.join(rel))
            } else {
                // Roots outside the parent workspace (e.g. explicit additional
                // read roots) are inherited unchanged; the parent already had
                // them, so this is not an escalation.
                root.clone()
            };
            if !parent_mapped_roots.contains(&mapped) {
                parent_mapped_roots.push(mapped);
            }
        }

        let mut roots = Vec::new();
        if allowed_rel_paths.is_empty() {
            roots = parent_mapped_roots.clone();
            if roots.is_empty() {
                roots.push(child_ws.clone());
            }
        } else {
            for rel in allowed_rel_paths {
                if rel.as_os_str().is_empty()
                    || rel.is_absolute()
                    || rel.components().any(|component| {
                        matches!(
                            component,
                            Component::ParentDir | Component::Prefix(_) | Component::RootDir
                        )
                    })
                    || rel
                        .to_str()
                        .is_none_or(|s| s.chars().any(crate::text::is_terminal_control))
                {
                    return Err(failure(
                        "invalid_path",
                        "allowed_paths entries must be safe workspace-relative paths",
                    ));
                }
                let joined = child_ws.join(rel);
                let resolved = crate::config::canonicalize_deepest(&joined);
                if !resolved.starts_with(&child_ws)
                    || is_repository_control_path(&resolved)
                    || protected.iter().any(|p| resolved.starts_with(p))
                    || (!parent_mapped_roots.is_empty()
                        && !parent_mapped_roots
                            .iter()
                            .any(|root| resolved.starts_with(root)))
                {
                    return Err(failure(
                        "path_denied",
                        "allowed_paths target escapes child workspace, parent roots, or hits protected storage",
                    ));
                }
                if !roots.contains(&resolved) {
                    roots.push(resolved);
                }
            }
        }

        let parent_ws_str = self
            .workspace
            .to_str()
            .ok_or_else(|| failure("invalid_path", "parent workspace is not UTF-8"))?;
        let child_ws_str = child_ws
            .to_str()
            .ok_or_else(|| failure("invalid_path", "child workspace is not UTF-8"))?;
        let parent_prefix = globset::escape(parent_ws_str).replace('\\', "\\\\");
        let child_prefix = globset::escape(child_ws_str).replace('\\', "\\\\");

        let mut rules = Vec::with_capacity(self.rules.len() * 2);
        for rule in &self.rules {
            rules.push(rule.clone());
            if let Some(norm) = &rule.normalized_glob
                && (norm == &parent_prefix || norm.starts_with(&format!("{parent_prefix}/")))
            {
                let suffix = &norm[parent_prefix.len()..];
                let remapped_norm = format!("{child_prefix}{suffix}");
                let matcher = GlobBuilder::new(&remapped_norm)
                    .literal_separator(true)
                    .build()
                    .map_err(|e| failure("invalid_config", e.to_string()))?
                    .compile_matcher();
                let mut remapped_config = rule.config.clone();
                if let Some(orig) = &rule.config.path_glob {
                    let remapped_pattern = if let Some(rest) = orig.strip_prefix(parent_ws_str) {
                        format!("{child_ws_str}{rest}")
                    } else {
                        format!("{child_ws_str}{suffix}")
                    };
                    remapped_config.path_glob = Some(remapped_pattern);
                }
                rules.push(Rule {
                    config: remapped_config,
                    normalized_glob: Some(remapped_norm),
                    path: Some(matcher),
                });
            }
        }

        Ok(Self {
            workspace: child_ws,
            roots,
            rules,
            host_protected: std::sync::RwLock::new(protected),
            // Root containment, once enforced anywhere up the chain, stays
            // enforced for every descendant so a deeper level cannot relax it.
            enforce_roots_in_bypass: self.enforce_roots_in_bypass
                || isolated
                || !allowed_rel_paths.is_empty(),
        })
    }
    /// Return a copy that explicitly denies `exec` in every permission mode.
    pub fn with_exec_denied(mut self) -> Self {
        self.rules.push(Rule {
            config: RuleConfig {
                effect: Effect::Deny,
                tool: Some("exec".into()),
                path_glob: None,
                executable: None,
                args_prefix: None,
            },
            normalized_glob: None,
            path: None,
        });
        self
    }
    pub(crate) fn fingerprint(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(b"saya-policy-v1\0");
        hash.update(self.workspace.as_os_str().as_encoded_bytes());
        for root in &self.roots {
            hash.update(root.as_os_str().as_encoded_bytes());
            hash.update([0]);
        }
        for rule in &self.rules {
            hash.update(format!("{:?}", rule.config).as_bytes());
            hash.update([0]);
        }
        hash.finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
    pub(crate) fn protect_host_paths(&self, paths: Vec<PathBuf>) -> Result<(), BoundaryError> {
        let mut protected = self
            .host_protected
            .write()
            .map_err(|_| failure("permission_error", "Protected resource lock failed"))?;
        for path in paths {
            protected.push(crate::execution::normalize_path(&path)?);
        }
        protected.sort();
        protected.dedup();
        Ok(())
    }
    /// Evaluate hard mode and root restrictions first, then deny > ask > allow.
    /// No model call, confirmation, mutation, or external I/O is performed here.
    pub fn evaluate(
        &self,
        mode: WorkMode,
        permissions: PermissionMode,
        op: &Operation,
    ) -> PolicyDecision {
        if let Target::File(path) = &op.target {
            if is_repository_control_path(path) {
                return decision(Decision::Deny, "repository_control_data");
            }
            match self.host_protected.read() {
                Ok(protected) if !protected.iter().any(|root| path.starts_with(root)) => {}
                _ => return decision(Decision::Deny, "host_managed_resource"),
            }
        }
        if op.tool == "subagent_merge"
            && let Target::Managed { paths, .. } = &op.target
        {
            if paths.is_empty() {
                return decision(Decision::Deny, "invalid_target");
            }
            for path in paths {
                if is_repository_control_path(path) {
                    return decision(Decision::Deny, "repository_control_data");
                }
                match self.host_protected.read() {
                    Ok(protected) if !protected.iter().any(|root| path.starts_with(root)) => {}
                    _ => return decision(Decision::Deny, "host_managed_resource"),
                }
            }
        }
        let read = crate::registry::is_local_read_tool(&op.tool)
            || matches!(
                &op.target,
                Target::External(descriptor) | Target::Builtin(descriptor)
                    if descriptor.effect == crate::registry::ToolEffect::ExternalReadOnly
            )
            || matches!(
                op.target,
                Target::Managed {
                    read_only: true,
                    ..
                }
            );
        let builtin_effect = match &op.target {
            Target::Builtin(descriptor) => Some(descriptor.effect),
            _ => None,
        };
        let web_read = builtin_effect == Some(crate::registry::ToolEffect::WebRead);
        let browser_read = builtin_effect == Some(crate::registry::ToolEffect::BrowserRead);
        let browser_write = builtin_effect == Some(crate::registry::ToolEffect::BrowserWrite);
        let input = op.tool == "ask_user";
        let control = matches!(op.target, Target::BackgroundControl);
        let metadata = matches!(op.target, Target::Metadata);
        if mode == WorkMode::Plan && !read && !web_read && !input && !control && !metadata {
            return decision(Decision::Deny, "plan_read_only");
        }
        let path = match &op.target {
            Target::File(path) => Some(path.as_path()),
            Target::Exec { cwd, .. } => Some(cwd.as_path()),
            Target::Managed { .. }
            | Target::Input
            | Target::BackgroundControl
            | Target::Metadata
            | Target::Builtin(_)
            | Target::External(_) => None,
        };
        if (permissions != PermissionMode::Bypass || self.enforce_roots_in_bypass)
            && !matches!(
                op.target,
                Target::Exec {
                    host_scope: Some(_),
                    ..
                }
            )
            && (path.is_some_and(|path| !self.roots.iter().any(|root| path.starts_with(root)))
                || (op.tool == "subagent_merge"
                    && matches!(&op.target, Target::Managed { paths, .. } if paths.iter().any(|p| !self.roots.iter().any(|root| p.starts_with(root))))))
        {
            return decision(Decision::Deny, "outside_roots");
        }
        let mut ask = false;
        let mut allow = false;
        for rule in &self.rules {
            if !rule.matches(op) {
                continue;
            }
            match rule.config.effect {
                Effect::Deny => return decision(Decision::Deny, "explicit_deny"),
                Effect::Ask => ask = true,
                Effect::Allow => allow = true,
            }
        }
        if permissions == PermissionMode::Bypass {
            return decision(Decision::Allow, "bypass");
        }
        if ask {
            return decision(Decision::Ask, "explicit_ask");
        }
        if permissions == PermissionMode::Manual {
            return decision(Decision::Ask, "manual_approval");
        }
        if matches!(
            op.target,
            Target::Managed {
                independent_review: true,
                ..
            }
        ) {
            return decision(Decision::ModelReview, "managed_memory_mutation");
        }
        if allow
            || read
            || web_read
            || browser_read
            || input
            || control
            || metadata
            || crate::registry::is_local_write_tool(&op.tool)
            || op.tool == "subagent_merge"
        {
            return decision(
                Decision::Allow,
                if allow {
                    "explicit_allow"
                } else {
                    "native_default"
                },
            );
        }
        if browser_write {
            return decision(Decision::ModelReview, "browser_write_review");
        }
        decision(Decision::ModelReview, "unmatched_exec")
    }

    /// Evaluate the complete requested operation. Schema-v1 static allow rules
    /// do not authorize model-supplied environment overrides. Hard restrictions,
    /// explicit ask, manual confirmation and bypass retain their precedence.
    pub fn evaluate_with_arguments(
        &self,
        mode: WorkMode,
        permissions: PermissionMode,
        op: &Operation,
        arguments: &serde_json::Value,
    ) -> PolicyDecision {
        let result = self.evaluate(mode, permissions, op);
        if op.tool == "exec"
            && result.reason == "explicit_allow"
            && has_exec_environment_override(arguments)
        {
            return decision(Decision::ModelReview, "exec_environment_override");
        }
        result
    }
}
impl Rule {
    fn matches(&self, op: &Operation) -> bool {
        if self
            .config
            .tool
            .as_ref()
            .is_some_and(|tool| tool != &op.tool)
        {
            return false;
        }
        let path = match &op.target {
            Target::File(path) => Some(path.as_path()),
            Target::Exec { cwd, .. } => Some(cwd.as_path()),
            Target::Managed { .. }
            | Target::Input
            | Target::BackgroundControl
            | Target::Metadata
            | Target::Builtin(_)
            | Target::External(_) => None,
        };
        let path_matches = self.path.as_ref().is_none_or(|pattern| {
            if let Target::Managed { paths, .. } = &op.target {
                if self.config.effect == Effect::Allow {
                    !paths.is_empty() && paths.iter().all(|path| pattern.is_match(path))
                } else {
                    paths.iter().any(|path| pattern.is_match(path))
                }
            } else {
                path.is_some_and(|path| pattern.is_match(path))
            }
        });
        if !path_matches {
            return false;
        }
        if self.config.executable.is_some() || self.config.args_prefix.is_some() {
            let Target::Exec {
                executable, args, ..
            } = &op.target
            else {
                return false;
            };
            if self
                .config
                .executable
                .as_ref()
                .is_some_and(|wanted| wanted != executable)
            {
                return false;
            }
            if self
                .config
                .args_prefix
                .as_ref()
                .is_some_and(|prefix| !args.starts_with(prefix))
            {
                return false;
            }
        }
        true
    }
}

/// Fail-closed tool gate for decisions that require no user or model review.
/// `Ask` and `ModelReview` are intentionally not treated as permission.
pub struct PolicyGate {
    policy: Arc<Policy>,
}
impl PolicyGate {
    pub fn new(policy: Arc<Policy>) -> Self {
        Self { policy }
    }
}
impl WriteGate for PolicyGate {
    fn authorize(
        &self,
        call: &ToolCall,
        context: &ToolContext,
        normalized_target: &Path,
    ) -> Result<bool, BoundaryError> {
        if std::fs::canonicalize(&context.workspace)
            .map_err(|e| failure("invalid_path", e.to_string()))?
            != self.policy.workspace
        {
            return Err(failure(
                "invalid_workspace",
                "policy workspace differs from run",
            ));
        }
        let operation = Operation::file(&context.workspace, &call.name, normalized_target)?;
        Ok(self
            .policy
            .evaluate(context.run.work_mode, context.run.permissions, &operation)
            .decision
            == Decision::Allow)
    }
}
impl ReadGate for PolicyGate {
    fn authorize(
        &self,
        call: &ToolCall,
        context: &ToolContext,
        normalized_target: &Path,
    ) -> Result<bool, BoundaryError> {
        WriteGate::authorize(self, call, context, normalized_target)
    }
}
impl ExecGate for PolicyGate {
    fn authorize(
        &self,
        plan: &ExecPlan,
        call: &ToolCall,
        context: &ToolContext,
    ) -> Result<bool, BoundaryError> {
        if std::fs::canonicalize(&context.workspace)
            .map_err(|e| failure("invalid_path", e.to_string()))?
            != self.policy.workspace
        {
            return Err(failure(
                "invalid_workspace",
                "policy workspace differs from run",
            ));
        }
        let operation = Operation::exec(plan)?;
        let arguments = serde_json::from_str(&call.arguments)
            .map_err(|e| failure("invalid_args", e.to_string()))?;
        Ok(self
            .policy
            .evaluate_with_arguments(
                context.run.work_mode,
                context.run.permissions,
                &operation,
                &arguments,
            )
            .decision
            == Decision::Allow)
    }
}
