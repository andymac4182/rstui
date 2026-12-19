//! Move the typed fields out of a v2 update. In particular, tool results
//! and patches can be large and need no intermediate JSON tree.
use super::acp;
use crate::acp::{TodoEntry, TodoStatus, ToolBody, ToolCallPatch, ToolKind, ToolStatus};
use agent_client_protocol::schema::MaybeUndefined;

pub(super) fn plan(entry: acp::PlanEntry) -> TodoEntry {
    use acp::{PlanEntryPriority as Priority, PlanEntryStatus as Status};
    TodoEntry {
        content: entry.content,
        status: match entry.status {
            Status::InProgress => TodoStatus::InProgress,
            Status::Completed => TodoStatus::Completed,
            Status::Cancelled => TodoStatus::Cancelled,
            _ => TodoStatus::Pending,
        },
        priority: match entry.priority {
            Priority::High => "high".into(),
            Priority::Medium => "medium".into(),
            Priority::Low => "low".into(),
            Priority::Other(label) => label,
            _ => String::new(),
        },
    }
}

fn body(part: acp::ToolCallContent) -> Option<ToolBody> {
    use acp::{ContentBlock as Block, DiffChangeOperation as Op, ToolCallContent as Item};
    Some(match part {
        Item::Content(content) => ToolBody::Text(match content.content {
            Block::Text(t) => t.text,
            Block::Image(_) => "[image]".into(),
            Block::Audio(_) => "[audio]".into(),
            Block::ResourceLink(link) => link.name,
            _ => return None,
        }),
        Item::Terminal(_) => ToolBody::Text("[terminal]".into()),
        Item::Session(child) => ToolBody::Text(format!("[session {}]", child.session_id.0)),
        Item::Diff(diff) => {
            let mut path = String::new();
            for change in diff.changes {
                let name = match change.operation {
                    Op::Add(c) | Op::Delete(c) | Op::Modify(c) => c.path,
                    Op::Copy(c) | Op::Move(c) => c.path,
                    _ => continue,
                };
                if !path.is_empty() {
                    path.push_str(", ");
                }
                path.push_str(&name.0.to_string_lossy());
            }
            ToolBody::Diff {
                path,
                text: diff.patch.map(|p| p.text).unwrap_or_default(),
            }
        }
        _ => return None,
    })
}

fn kind(value: &acp::ToolKind) -> ToolKind {
    use acp::ToolKind as K;
    match value {
        K::Read => ToolKind::Read,
        K::Edit => ToolKind::Edit,
        K::Delete => ToolKind::Delete,
        K::Move => ToolKind::Move,
        K::Search => ToolKind::Search,
        K::Execute => ToolKind::Execute,
        K::Think => ToolKind::Think,
        K::Fetch => ToolKind::Fetch,
        K::SwitchMode => ToolKind::SwitchMode,
        _ => ToolKind::Other,
    }
}

fn status(value: &acp::ToolCallStatus) -> ToolStatus {
    use acp::ToolCallStatus as S;
    match value {
        S::InProgress => ToolStatus::InProgress,
        S::Completed => ToolStatus::Completed,
        S::Failed => ToolStatus::Failed,
        S::Paused => ToolStatus::Paused,
        S::Cancelled => ToolStatus::Cancelled,
        _ => ToolStatus::Pending,
    }
}

pub(super) fn tool(update: acp::ToolCallUpdate) -> ToolCallPatch {
    // Omitted fields preserve the last value. Explicit null clears it.
    let title = match update.title {
        MaybeUndefined::Undefined => update.name.take(),
        MaybeUndefined::Null => Some(update.name.take().unwrap_or_else(|| "tool".into())),
        MaybeUndefined::Value(t) => Some(t),
    };
    ToolCallPatch {
        id: update.tool_call_id.0.to_string(),
        title,
        kind: match update.kind {
            MaybeUndefined::Null => Some(ToolKind::Other),
            value => value.value().map(kind),
        },
        status: match update.status {
            MaybeUndefined::Null => Some(ToolStatus::Pending),
            value => value.value().map(status),
        },
        input: update
            .raw_input
            .as_opt_ref()
            .map(super::super::compact_input),
        body: match update.content {
            MaybeUndefined::Undefined => None,
            MaybeUndefined::Null => Some(Vec::new()),
            MaybeUndefined::Value(parts) => Some(parts.into_iter().filter_map(body).collect()),
        },
    }
}
