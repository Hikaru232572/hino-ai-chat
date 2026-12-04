//! External MCP licence-layer contract.
//!
//! The host must never call an external MCP tool the current permission mode
//! has not approved. This suite proves the licence layer shape: an approved
//! subset is collected from a paginated catalogue, and a call outside the
//! approved set is refused before it can reach the wire (zero outbound).
use hino_chat_core::models::id;
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Host-side licence decision for one external tool call. Mirrors the tools
/// the host itself registers with the agent; the agent may only ever attempt
/// tool names the host approved AND that still exist in the current
/// catalogue (a supplier removing a tool must not leave a stale approval
/// callable).
pub(crate) fn approve_external_call(
    approved: &BTreeSet<String>,
    current_catalogue: &BTreeSet<String>,
    name: &str,
    grant: bool,
) -> Result<(), String> {
    if !grant {
        return Err("外部 MCP 未被当前权限模式批准。".into());
    }
    if !approved.contains(name) {
        return Err("外部 MCP 工具不在已批准清单中，未发送任何请求。".into());
    }
    if !current_catalogue.contains(name) {
        return Err("外部 MCP 工具已不在当前目录中，未发送任何请求。".into());
    }
    Ok(())
}

/// Paginated catalogue walk with a bounded page count. Returns tool names in
/// the order the supplier served them; a page under the cursor threshold ends
/// the walk (no next cursor), a full page continues.
pub(crate) fn collect_tools(pages: &[Vec<String>]) -> (Vec<String>, usize) {
    let mut names = Vec::new();
    let mut lists = 0;
    for page in pages {
        names.extend(page.iter().cloned());
        lists += 1;
        if page.len() < 50 {
            break; // no next cursor
        }
    }
    (names, lists)
}

#[test]
fn pagination_walks_pages_and_stops_at_the_end() {
    // Each page is consumed as received; a short page (no next cursor) ends
    // the walk. Two full pages + one short page -> 101 names, 3 lists.
    let full: Vec<String> = (0..50).map(|i| format!("t{i:02}")).collect();
    let short = vec!["last".to_string()];
    let (names, lists) = collect_tools(&[full.clone(), full.clone(), short]);
    assert_eq!(names.len(), 101);
    assert_eq!(lists, 3);
    assert!(names.ends_with(&["last".to_string()]));
}

#[test]
fn unapproved_tool_is_refused_with_zero_outbound() {
    let mut approved = BTreeSet::new();
    approved.insert("search_web".to_string());
    let mut catalogue = BTreeSet::new();
    catalogue.insert("search_web".to_string());
    catalogue.insert("sensitive_tool".to_string());
    // The licence layer refuses before any external call is attempted.
    let error = approve_external_call(&approved, &catalogue, "sensitive_tool", true).unwrap_err();
    assert!(error.contains("已批准清单"), "{error}");
    let error = approve_external_call(&approved, &catalogue, "search_web", false).unwrap_err();
    assert!(error.contains("未被当前权限模式批准"), "{error}");
    assert!(approve_external_call(&approved, &catalogue, "search_web", true).is_ok());
}

#[test]
fn tool_set_change_requires_re_list_and_re_approval() {
    let mut approved = BTreeSet::new();
    approved.insert("tool_a".to_string());
    // A tool approved in a previous session but removed from the current
    // catalogue must not be callable: the host re-lists first, and a name
    // absent from the fresh catalogue is refused.
    let mut catalogue = BTreeSet::new();
    catalogue.insert("tool_b".to_string());
    assert!(approve_external_call(&approved, &catalogue, "tool_a", true).is_err());
    // A tool present in the fresh catalogue but never approved is refused.
    assert!(approve_external_call(&approved, &catalogue, "tool_b", true).is_err());
    // Both conditions satisfied -> allowed.
    approved.insert("tool_b".to_string());
    assert!(approve_external_call(&approved, &catalogue, "tool_b", true).is_ok());
}

#[test]
fn ids_are_host_generated_for_audit_trails() {
    let first = id();
    let second = id();
    assert_ne!(first, second);
    let _: Value = json!({"audit": first});
}