use herdr_snapshot::snapshot::parse_lists;
use serde_json::json;

const WORKSPACES: &[u8] = include_bytes!("fixtures/workspace-list.json");
const TABS: &[u8] = include_bytes!("fixtures/tab-list.json");
const PANES: &[u8] = include_bytes!("fixtures/pane-list.json");

#[test]
fn parses_anonymized_herdr_095_lists_into_content_free_entities() {
    let snapshot = parse_lists("default", WORKSPACES, TABS, PANES).unwrap();
    let value = serde_json::to_value(snapshot).unwrap();
    assert_eq!(value["entities"].as_array().unwrap().len(), 6);
    assert_eq!(
        value["entities"][0],
        json!({
            "kind": "workspace", "workspace_id": "w1", "agent_status": "idle"
        })
    );
    assert_eq!(
        value["entities"][2],
        json!({
            "kind": "pane", "workspace_id": "w1", "tab_id": "w1:t1",
            "pane_id": "w1:p1", "agent": "codex", "agent_status": "idle"
        })
    );
}

#[test]
fn ignores_order_focus_revisions_and_every_content_field() {
    let original = parse_lists("default", WORKSPACES, TABS, PANES).unwrap();
    let mut workspaces: serde_json::Value = serde_json::from_slice(WORKSPACES).unwrap();
    let mut tabs: serde_json::Value = serde_json::from_slice(TABS).unwrap();
    let mut panes: serde_json::Value = serde_json::from_slice(PANES).unwrap();
    for (response, field) in [
        (&mut workspaces, "workspaces"),
        (&mut tabs, "tabs"),
        (&mut panes, "panes"),
    ] {
        let rows = response["result"][field].as_array_mut().unwrap();
        rows.reverse();
        for row in rows {
            for field in [
                "cwd",
                "foreground_cwd",
                "terminal_title",
                "terminal_title_stripped",
                "label",
                "text",
                "prompt",
                "output",
                "worktree",
            ] {
                row[field] = json!("PRIVATE_CONTENT /private/project");
            }
            row["focused"] = json!(true);
            row["revision"] = json!(999);
            row["state_change_seq"] = json!(888);
        }
    }
    let changed = parse_lists(
        "default",
        &serde_json::to_vec(&workspaces).unwrap(),
        &serde_json::to_vec(&tabs).unwrap(),
        &serde_json::to_vec(&panes).unwrap(),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_vec(&original).unwrap(),
        serde_json::to_vec(&changed).unwrap()
    );
}

#[test]
fn rejects_duplicate_ids_orphaned_entities_and_untrusted_identifiers() {
    for mutate in [0, 1, 2, 3] {
        let mut panes: serde_json::Value = serde_json::from_slice(PANES).unwrap();
        match mutate {
            0 => {
                let row = panes["result"]["panes"][0].clone();
                panes["result"]["panes"].as_array_mut().unwrap().push(row);
            }
            1 => panes["result"]["panes"][0]["workspace_id"] = json!("w9"),
            2 => panes["result"]["panes"][0]["tab_id"] = json!("w1:t9"),
            _ => panes["result"]["panes"][0]["pane_id"] = json!("/private/project"),
        }
        assert!(
            parse_lists(
                "default",
                WORKSPACES,
                TABS,
                &serde_json::to_vec(&panes).unwrap()
            )
            .is_err(),
            "case {mutate}"
        );
    }
}

#[test]
fn rejects_missing_malformed_null_or_unknown_states_without_echoing_input() {
    for input in [
        b"PRIVATE_CONTENT".as_slice(),
        b"{}",
        b"{\"result\":{\"panes\":null}}",
        b"{\"error\":{\"message\":\"PRIVATE_CONTENT\"}}",
    ] {
        let error = parse_lists("default", WORKSPACES, TABS, input).unwrap_err();
        assert!(!error.contains("PRIVATE_CONTENT"));
    }
    let mut panes: serde_json::Value = serde_json::from_slice(PANES).unwrap();
    panes["result"]["panes"][0]["agent_status"] = json!("PRIVATE_CONTENT");
    assert!(
        parse_lists(
            "default",
            WORKSPACES,
            TABS,
            &serde_json::to_vec(&panes).unwrap()
        )
        .is_err()
    );
}

#[test]
fn reports_initial_additions_removals_and_all_agent_transitions() {
    use herdr_snapshot::snapshot::{AgentStatus, Entity, compare};
    let original = parse_lists("default", WORKSPACES, TABS, PANES).unwrap();
    let initial = compare(None, &original).unwrap();
    assert!(initial.initial);
    assert_eq!(initial.added.len(), 6);
    assert!(compare(Some(&original), &original).is_none());
    for status in [
        AgentStatus::Blocked,
        AgentStatus::Working,
        AgentStatus::Done,
        AgentStatus::Unknown,
    ] {
        let mut next = original.clone();
        if let Entity::Pane { agent_status, .. } = &mut next.entities[2] {
            *agent_status = status;
        }
        let diff = compare(Some(&original), &next).unwrap();
        assert_eq!(diff.transitions.len(), 1);
        assert_eq!(diff.transitions[0].before, original.entities[2]);
        assert_eq!(diff.transitions[0].after, next.entities[2]);
        assert!(diff.added.is_empty());
        assert!(diff.removed.is_empty());
    }
    let mut next = original.clone();
    next.entities
        .retain(|entity| !matches!(entity, Entity::Pane { pane_id, .. } if pane_id == "w2:p1"));
    let removed = compare(Some(&original), &next).unwrap();
    assert_eq!(removed.removed.len(), 1);
    assert!(removed.added.is_empty());
    let added = compare(Some(&next), &original).unwrap();
    assert_eq!(added.added.len(), 1);
    assert!(added.removed.is_empty());
    next = original.clone();
    next.reachable = false;
    let offline = compare(Some(&original), &next).unwrap();
    assert!(!offline.reachability.unwrap().after);
    assert!(offline.removed.is_empty());
    assert!(compare(Some(&next), &next).is_none());
    let recovered = compare(Some(&next), &original).unwrap();
    assert!(recovered.reachability.unwrap().after);
}
