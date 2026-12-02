use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    Blocked,
    Idle,
    Done,
    Working,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    Pi,
    Claude,
    Codex,
    Gemini,
    Cursor,
    Devin,
    Agy,
    Cline,
    Omp,
    Mastracode,
    Opencode,
    Copilot,
    Kimi,
    Kiro,
    Droid,
    Amp,
    Grok,
    Hermes,
    Kilo,
    Qodercli,
    Qwen,
    Letta,
    Maki,
    Muse,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Entity {
    Workspace {
        workspace_id: String,
        agent_status: AgentStatus,
    },
    Tab {
        workspace_id: String,
        tab_id: String,
        agent_status: AgentStatus,
    },
    Pane {
        workspace_id: String,
        tab_id: String,
        pane_id: String,
        agent: Option<AgentKind>,
        agent_status: AgentStatus,
    },
}

impl Entity {
    fn key(&self) -> (&str, u8, &str) {
        match self {
            Self::Workspace { workspace_id, .. } => (workspace_id, 0, workspace_id),
            Self::Tab {
                workspace_id,
                tab_id,
                ..
            } => (workspace_id, 1, tab_id),
            Self::Pane {
                workspace_id,
                pane_id,
                ..
            } => (workspace_id, 2, pane_id),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub schema_version: u8,
    pub session: String,
    pub reachable: bool,
    pub entities: Vec<Entity>,
}

#[derive(Deserialize)]
struct Envelope<T> {
    result: T,
}

#[derive(Deserialize)]
struct Workspaces {
    workspaces: Vec<Workspace>,
}

#[derive(Deserialize)]
struct Workspace {
    workspace_id: String,
    agent_status: AgentStatus,
}

#[derive(Deserialize)]
struct Tabs {
    tabs: Vec<Tab>,
}

#[derive(Deserialize)]
struct Tab {
    workspace_id: String,
    tab_id: String,
    agent_status: AgentStatus,
}

#[derive(Deserialize)]
struct Panes {
    panes: Vec<Pane>,
}

#[derive(Deserialize)]
struct Pane {
    workspace_id: String,
    tab_id: String,
    pane_id: String,
    agent: Option<AgentKind>,
    agent_status: AgentStatus,
}

pub fn parse_lists(
    session: &str,
    workspaces: &[u8],
    tabs: &[u8],
    panes: &[u8],
) -> Result<Snapshot, String> {
    let workspaces: Envelope<Workspaces> =
        serde_json::from_slice(workspaces).map_err(|_| "invalid Herdr workspace response")?;
    let tabs: Envelope<Tabs> =
        serde_json::from_slice(tabs).map_err(|_| "invalid Herdr tab response")?;
    let panes: Envelope<Panes> =
        serde_json::from_slice(panes).map_err(|_| "invalid Herdr pane response")?;
    let mut entities = Vec::new();
    entities.extend(
        workspaces
            .result
            .workspaces
            .into_iter()
            .map(|workspace| Entity::Workspace {
                workspace_id: workspace.workspace_id,
                agent_status: workspace.agent_status,
            }),
    );
    entities.extend(tabs.result.tabs.into_iter().map(|tab| Entity::Tab {
        workspace_id: tab.workspace_id,
        tab_id: tab.tab_id,
        agent_status: tab.agent_status,
    }));
    entities.extend(panes.result.panes.into_iter().map(|pane| Entity::Pane {
        workspace_id: pane.workspace_id,
        tab_id: pane.tab_id,
        pane_id: pane.pane_id,
        agent: pane.agent,
        agent_status: pane.agent_status,
    }));
    entities.sort_by(|a, b| a.key().cmp(&b.key()));
    let snapshot = Snapshot {
        schema_version: 1,
        session: session.into(),
        reachable: true,
        entities,
    };
    snapshot.validate()?;
    Ok(snapshot)
}

impl Snapshot {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != 1 || !valid_session(&self.session) {
            return Err("unsupported snapshot version or session".into());
        }
        let mut keys = BTreeSet::new();
        let mut workspaces = BTreeSet::new();
        let mut tabs = BTreeSet::new();
        for entity in &self.entities {
            if !keys.insert(entity.key()) {
                return Err("duplicate Herdr identifier".into());
            }
            match entity {
                Entity::Workspace { workspace_id, .. } => {
                    workspaces.insert(workspace_id.as_str());
                }
                Entity::Tab {
                    workspace_id,
                    tab_id,
                    ..
                } => {
                    tabs.insert((workspace_id.as_str(), tab_id.as_str()));
                }
                Entity::Pane { .. } => {}
            }
        }
        for entity in &self.entities {
            let workspace_id = entity.key().0;
            if !identifier(workspace_id, "w") || !workspaces.contains(workspace_id) {
                return Err("invalid or missing Herdr workspace identifier".into());
            }
            match entity {
                Entity::Workspace { .. } => {}
                Entity::Tab { tab_id, .. } => {
                    if !identifier(tab_id, &format!("{workspace_id}:t")) {
                        return Err("invalid Herdr tab identifier".into());
                    }
                }
                Entity::Pane {
                    tab_id, pane_id, ..
                } => {
                    if !tabs.contains(&(workspace_id, tab_id.as_str()))
                        || !identifier(pane_id, &format!("{workspace_id}:p"))
                    {
                        return Err("invalid or missing Herdr pane parent or identifier".into());
                    }
                }
            }
        }
        Ok(())
    }
}

fn identifier(value: &str, prefix: &str) -> bool {
    value.strip_prefix(prefix).is_some_and(|suffix| {
        !suffix.is_empty()
            && suffix.len() <= 32
            && suffix.bytes().all(|c| c.is_ascii_alphanumeric())
    })
}

pub fn valid_session(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

#[derive(Debug, Serialize)]
pub struct Diff {
    pub schema_version: u8,
    pub session: String,
    pub initial: bool,
    pub reachability: Option<ReachabilityChange>,
    pub added: Vec<Entity>,
    pub removed: Vec<Entity>,
    pub transitions: Vec<Transition>,
}

#[derive(Debug, Serialize)]
pub struct ReachabilityChange {
    pub before: Option<bool>,
    pub after: bool,
}

#[derive(Debug, Serialize)]
pub struct Transition {
    pub before: Entity,
    pub after: Entity,
}

pub fn compare(previous: Option<&Snapshot>, next: &Snapshot) -> Option<Diff> {
    let before: BTreeMap<_, _> = previous
        .into_iter()
        .flat_map(|snapshot| &snapshot.entities)
        .map(|entity| (entity.key(), entity))
        .collect();
    let after: BTreeMap<_, _> = next
        .entities
        .iter()
        .map(|entity| (entity.key(), entity))
        .collect();
    let added: Vec<_> = after
        .iter()
        .filter(|(key, _)| !before.contains_key(*key))
        .map(|(_, entity)| (*entity).clone())
        .collect();
    let removed: Vec<_> = before
        .iter()
        .filter(|(key, _)| !after.contains_key(*key))
        .map(|(_, entity)| (*entity).clone())
        .collect();
    let transitions: Vec<_> = after
        .iter()
        .filter_map(|(key, entity)| {
            let old = before.get(key)?;
            (*old != *entity).then(|| Transition {
                before: (*old).clone(),
                after: (*entity).clone(),
            })
        })
        .collect();
    let reachability =
        (previous.map(|snapshot| snapshot.reachable) != Some(next.reachable)).then(|| {
            ReachabilityChange {
                before: previous.map(|snapshot| snapshot.reachable),
                after: next.reachable,
            }
        });
    if previous.is_some()
        && added.is_empty()
        && removed.is_empty()
        && transitions.is_empty()
        && reachability.is_none()
    {
        return None;
    }
    Some(Diff {
        schema_version: 1,
        session: next.session.clone(),
        initial: previous.is_none(),
        reachability,
        added,
        removed,
        transitions,
    })
}
