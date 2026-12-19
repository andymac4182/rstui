//! The **renderer walk** — `spec.root` → [`UiNode`], mapping the 26
//! json-render standard components onto the projection target. Ported
//! from `packages/ink/src/renderer.tsx` (the element walk, `visible`,
//! `repeat`, child-by-key recursion) and `components/standard.tsx` (the
//! per-component terminal rendering).
//!
//! # The walk
//!
//! From the root key, per element: evaluate `visible` (skip if false);
//! collect `$bindState`/`$bindItem` write-back paths; resolve props;
//! expand `repeat` (render children once per item of the state array,
//! with a [`RepeatScope`]); recurse children by key (a missing key is a
//! visible `[Missing: key]` placeholder unless a `loading` flag is set,
//! mirroring the reference). An unknown component type is
//! [`UiNode::Placeholder`] so progressive rendering degrades instead of
//! breaking.
//!
//! `safeColor`/`safeBoxProps` are honoured: a `flexDirection`/justify maps
//! onto [`Justify`]/[`CrossAlign`]. A `"color"` prop is a theme token
//! (`success`, `chart2`, …) resolved against the active palette with a
//! raw `#hex`/named fallback. The chart components
//! (`BarChart`/`LineChart`/`PieChart`/`Sparkline`/…) project to a real
//! themed [`UiNode::Chart`] via the shared [`crate::chart`] builder; an
//! unknown component is a `Placeholder`, never a panic.

use serde_json::Value;

use rstui_core::{Alignment, Modifier, Style};

use super::expr::{
    RepeatScope, ResolveScope, coerce_to_string, evaluate_visibility, resolve_bindings,
    resolve_element_props,
};
use super::spec::Spec;
use crate::color::{Palette, parse_token};
use crate::tree::{ChartKind, CrossAlign, Justify, KeyValueRow, Severity, TextVariant, UiNode};

/// Whether the spec is still streaming. When `true`, a child key that is
/// not yet in the element map renders nothing (the reference suppresses
/// the `[Missing]` warning while `loading`); when `false` it renders a
/// visible `[Missing: key]` placeholder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Loading(pub bool);

/// Projects a parsed [`Spec`] to a [`UiNode`] by walking from the root,
/// resolving every binding/expression against `scope`. Total: a missing
/// root, a cycle, or any malformed element degrades to a placeholder.
#[must_use]
pub fn project(spec: &Spec, scope: &ResolveScope<'_>, loading: Loading) -> UiNode {
    project_with_limit(
        spec,
        scope,
        loading,
        crate::a2ui::catalog::MAX_PROJECTION_NODES,
    )
}

/// Like [`project`], with a caller-chosen bound on element visits including
/// repeats, missing entries and hidden children. The default matches the
/// A2UI catalog. A truncated branch ends in a visible placeholder. This
/// budget applies to document traversal, not the size of a property or the
/// number of rows a composite component can generate from one property.
#[must_use]
pub fn project_with_limit(
    spec: &Spec,
    scope: &ResolveScope<'_>,
    loading: Loading,
    visits: usize,
) -> UiNode {
    if spec.root.is_empty() {
        return UiNode::Placeholder(String::new());
    }
    let mut guard = RecursionGuard::new(visits);
    project_element(&spec.root, spec, scope, loading, &mut guard).unwrap_or(UiNode::Spacer)
}

const MAX_DEPTH: usize = crate::a2ui::catalog::MAX_PROJECTION_DEPTH;

struct RecursionGuard<'spec> {
    path: [&'spec str; MAX_DEPTH],
    depth: usize,
    remaining: usize,
    truncated: bool,
}

impl RecursionGuard<'_> {
    fn new(remaining: usize) -> Self {
        Self {
            path: [""; MAX_DEPTH],
            depth: 0,
            remaining,
            truncated: false,
        }
    }
}

fn project_element<'spec>(
    key: &'spec str,
    spec: &'spec Spec,
    scope: &ResolveScope<'_>,
    loading: Loading,
    guard: &mut RecursionGuard<'spec>,
) -> Option<UiNode> {
    if guard.remaining == 0 {
        guard.truncated = true;
        return Some(UiNode::Placeholder("projection limit".to_owned()));
    }
    guard.remaining -= 1;
    if guard.depth == MAX_DEPTH || guard.path[..guard.depth].contains(&key) {
        return Some(UiNode::Placeholder("cycle".to_owned()));
    }
    let Some(element) = spec.element(key) else {
        return (!loading.0).then(|| UiNode::Placeholder(format!("Missing: {key}")));
    };
    if !evaluate_visibility(element.visible.as_ref(), scope) {
        return None;
    }
    let bindings = resolve_bindings(&element.props, scope);
    let props = Value::Object(resolve_element_props(&element.props, scope));

    guard.path[guard.depth] = key;
    guard.depth += 1;
    let mut children = Vec::new();
    let mut append = |current: &ResolveScope<'_>| {
        for child in &element.children {
            children.extend(project_element(child, spec, current, loading, guard));
            if guard.truncated {
                return false;
            }
        }
        true
    };
    if let Some(repeat) = &element.repeat {
        if !element.children.is_empty() {
            if let Some(Value::Array(items)) = scope.model.get(&repeat.state_path) {
                // Do not clone a whole data set before applying the visit
                // limit. Keep the current item's pointer buffer between rows.
                use std::fmt::Write;
                let mut item = RepeatScope {
                    base_path: repeat.state_path.clone(),
                    ..RepeatScope::default()
                };
                for (index, value) in items.iter().enumerate() {
                    item.item.clone_from(value);
                    item.index = index;
                    item.base_path.truncate(repeat.state_path.len());
                    write!(&mut item.base_path, "/{index}").expect("writing a string");
                    if !append(&scope.with_repeat(&item)) {
                        break;
                    }
                }
            }
        }
    } else {
        append(scope);
    }
    guard.depth -= 1;
    Some(map_component(
        &element.type_name,
        &props,
        children,
        key,
        &bindings,
        &element.on,
        scope.palette,
    ))
}

/// `safeColor`: drop colours invisible on a dark terminal (the reference
/// `INVISIBLE_COLORS` set).
fn is_invisible_color(color: &str) -> bool {
    matches!(color, "black" | "#000" | "#000000")
}

/// Maps a JSON colour name to an rstui [`Color`](rstui_core::Color), or
/// `None` for absent/invisible (so the terminal default applies).
fn parse_color(value: Option<&Value>) -> Option<rstui_core::Color> {
    let name = value?.as_str()?;
    if is_invisible_color(name) {
        return None;
    }
    Some(match name {
        "red" => rstui_core::Color::Red,
        "green" => rstui_core::Color::Green,
        "yellow" => rstui_core::Color::Yellow,
        "blue" => rstui_core::Color::Blue,
        "magenta" => rstui_core::Color::Magenta,
        "cyan" => rstui_core::Color::Cyan,
        "white" => rstui_core::Color::White,
        "gray" | "grey" => rstui_core::Color::Gray,
        _ => return None,
    })
}

fn prop_str<'value>(props: &'value Value, key: &str) -> Option<&'value str> {
    props.as_object()?.get(key)?.as_str()
}

fn prop_bool(props: &Value, key: &str) -> bool {
    props
        .as_object()
        .and_then(|object| object.get(key))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn prop_f64(props: &Value, key: &str) -> Option<f64> {
    props.as_object()?.get(key)?.as_f64()
}

fn prop_value<'value>(props: &'value Value, key: &str) -> Option<&'value Value> {
    props.as_object()?.get(key)
}

/// The text style for an Ink-style `Text` element's modifier props
/// (`bold`/`italic`/`underline`/`strikethrough`/`dimColor`/`inverse` +
/// `color`).
fn text_style(props: &Value, palette: &crate::color::Palette) -> Style {
    let mut style = Style::new();
    // A `"color"` prop is a theme token (`success`, `chart2`, …) or a
    // raw `#hex`/named fallback, resolved against the active palette;
    // the legacy named-only `parse_color` is the last resort.
    if let Some(color) = prop_str(props, "color")
        .and_then(crate::color::parse_token)
        .map(|token| palette.resolve(token))
        .or_else(|| parse_color(prop_value(props, "color")))
    {
        style = style.fg(color);
    }
    if prop_bool(props, "bold") {
        style = style.add_modifier(Modifier::BOLD);
    }
    if prop_bool(props, "italic") {
        style = style.add_modifier(Modifier::ITALIC);
    }
    if prop_bool(props, "underline") {
        style = style.add_modifier(Modifier::UNDERLINED);
    }
    if prop_bool(props, "strikethrough") {
        style = style.add_modifier(Modifier::CROSSED_OUT);
    }
    if prop_bool(props, "dimColor") {
        style = style.add_modifier(Modifier::DIM);
    }
    if prop_bool(props, "inverse") {
        style = style.add_modifier(Modifier::REVERSED);
    }
    style
}

fn justify_from(value: Option<&str>) -> Justify {
    match value {
        Some("center") => Justify::Center,
        Some("flex-end") => Justify::End,
        Some("space-between") => Justify::SpaceBetween,
        Some("space-around") => Justify::SpaceAround,
        Some("space-evenly") => Justify::SpaceEvenly,
        Some("stretch") => Justify::Stretch,
        _ => Justify::Start,
    }
}

fn align_from(value: Option<&str>) -> CrossAlign {
    match value {
        Some("flex-start") => CrossAlign::Start,
        Some("center") => CrossAlign::Center,
        Some("flex-end") => CrossAlign::End,
        _ => CrossAlign::Stretch,
    }
}

fn severity_from_variant(value: Option<&str>) -> Severity {
    match value {
        Some("info") => Severity::Info,
        Some("success") => Severity::Success,
        Some("warning") => Severity::Warning,
        Some("error") => Severity::Error,
        _ => Severity::Neutral,
    }
}

fn one_styled(text: String, style: Style) -> UiNode {
    UiNode::Text {
        spans: vec![(text, style)],
        variant: TextVariant::Body,
        align: Alignment::Left,
        wrap: false,
    }
}

/// Coerces a `KeyValue.value` (string | number | array) to display text
/// the way the reference `coerceToString` does.
fn coerce_kv_value(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::Array(items)) => items
            .iter()
            .map(coerce_to_string)
            .collect::<Vec<_>>()
            .join(", "),
        Some(other) => coerce_to_string(other),
    }
}

/// Maps one resolved element (its type, resolved props, already-projected
/// children) onto a [`UiNode`]. The 26 standard components plus the
/// unknown-type fallback. `node_id`/`bindings`/`on` thread interaction
/// identity through to the interactive variants.
#[allow(clippy::too_many_lines)]
fn map_component(
    type_name: &str,
    props: &Value,
    children: Vec<UiNode>,
    node_id: &str,
    bindings: &std::collections::BTreeMap<String, String>,
    on: &serde_json::Map<String, Value>,
    palette: &crate::color::Palette,
) -> UiNode {
    match type_name {
        "Box" => {
            let direction = prop_str(props, "flexDirection");
            let mut children = children;
            let mut justify = justify_from(prop_str(props, "justifyContent"));
            if matches!(direction, Some("row-reverse" | "column-reverse")) {
                children.reverse();
                justify = match justify {
                    Justify::Start => Justify::End,
                    Justify::End => Justify::Start,
                    other => other,
                };
            }
            let align = align_from(prop_str(props, "alignItems"));
            if matches!(direction, Some("row") | Some("row-reverse")) {
                UiNode::Row {
                    children,
                    justify,
                    align,
                }
            } else {
                // Ink's default flexDirection is column for our purposes
                // (a terminal stacks); row only when explicitly asked.
                UiNode::Column {
                    children,
                    justify,
                    align,
                }
            }
        }
        "Text" => {
            let text = prop_str(props, "text").unwrap_or("").to_owned();
            UiNode::Text {
                spans: vec![(text, text_style(props, palette))],
                variant: TextVariant::Body,
                align: Alignment::Left,
                wrap: matches!(prop_str(props, "wrap"), Some("wrap") | None),
            }
        }
        "Newline" => one_styled(String::new(), Style::new()),
        "Spacer" => UiNode::Spacer,
        "Heading" => {
            let variant = match prop_str(props, "level") {
                Some("h1") => TextVariant::H1,
                Some("h3") => TextVariant::H3,
                Some("h4") => TextVariant::H4,
                _ => TextVariant::H2,
            };
            let mut style = Style::new();
            if let Some(color) = prop_str(props, "color")
                .and_then(crate::color::parse_token)
                .map(|token| palette.resolve(token))
                .or_else(|| parse_color(prop_value(props, "color")))
            {
                style = style.fg(color);
            }
            UiNode::Text {
                spans: vec![(prop_str(props, "text").unwrap_or("").to_owned(), style)],
                variant,
                align: Alignment::Left,
                wrap: false,
            }
        }
        "Divider" => UiNode::Divider {
            vertical: false,
            label: prop_str(props, "title").map(str::to_owned),
        },
        "Badge" => UiNode::Badge {
            label: prop_str(props, "label").unwrap_or("").to_owned(),
            severity: severity_from_variant(prop_str(props, "variant")),
        },
        "Spinner" => UiNode::Spinner {
            tick: 0,
            label: prop_str(props, "label").map(str::to_owned),
        },
        "ProgressBar" => UiNode::Gauge {
            ratio: prop_f64(props, "progress").unwrap_or(0.0).clamp(0.0, 1.0),
            label: prop_str(props, "label").map(str::to_owned),
        },
        "Sparkline" => chart_node(ChartKind::Sparkline, props, palette),
        "BarChart" | "Bar" => chart_node(ChartKind::Bar, props, palette),
        "LineChart" | "Line" => chart_node(ChartKind::Line, props, palette),
        "AreaChart" | "Area" => chart_node(ChartKind::Area, props, palette),
        "PieChart" | "Pie" | "DonutChart" | "Donut" => chart_node(ChartKind::Pie, props, palette),
        "ScatterPlot" | "Scatter" => chart_node(ChartKind::Scatter, props, palette),
        "Histogram" => chart_node(ChartKind::Histogram, props, palette),
        "StackedBarChart" | "StackedBar" => chart_node(ChartKind::StackedBar, props, palette),
        "Heatmap" => chart_node(ChartKind::Heatmap, props, palette),
        "Table" => table(props),
        "List" => list(props),
        "ListItem" => {
            let mut spans = Vec::new();
            if let Some(leading) = prop_str(props, "leading") {
                spans.push((format!("{leading} "), Style::new()));
            }
            spans.push((
                prop_str(props, "title").unwrap_or("").to_owned(),
                Style::new().add_modifier(Modifier::BOLD),
            ));
            if let Some(subtitle) = prop_str(props, "subtitle") {
                spans.push((
                    format!("  {subtitle}"),
                    Style::new().add_modifier(Modifier::DIM),
                ));
            }
            if let Some(trailing) = prop_str(props, "trailing") {
                spans.push((format!("  {trailing}"), Style::new()));
            }
            UiNode::Text {
                spans,
                variant: TextVariant::Body,
                align: Alignment::Left,
                wrap: false,
            }
        }
        "Card" => UiNode::Card {
            title: prop_str(props, "title").map(str::to_owned),
            child: Box::new(if children.len() == 1 {
                children.into_iter().next().unwrap_or(UiNode::Spacer)
            } else {
                UiNode::Column {
                    children,
                    justify: Justify::Start,
                    align: CrossAlign::Stretch,
                }
            }),
        },
        "KeyValue" => UiNode::KeyValue(vec![KeyValueRow {
            key: prop_str(props, "label").unwrap_or("").to_owned(),
            value: coerce_kv_value(prop_value(props, "value")),
        }]),
        "Link" => {
            let href = prop_str(props, "url").unwrap_or("").to_owned();
            UiNode::Link {
                id: node_id.to_owned(),
                label: prop_str(props, "label").unwrap_or("").to_owned(),
                href,
                focused: false,
            }
        }
        "StatusLine" => UiNode::StatusLine {
            severity: severity_from_variant(prop_str(props, "status")),
            text: prop_str(props, "text").unwrap_or("").to_owned(),
        },
        "Metric" => {
            let mut spans = vec![
                (
                    format!("{} ", prop_str(props, "label").unwrap_or("")),
                    Style::new().add_modifier(Modifier::DIM),
                ),
                (
                    prop_str(props, "value").unwrap_or("").to_owned(),
                    Style::new().add_modifier(Modifier::BOLD),
                ),
            ];
            if let Some(detail) = prop_str(props, "detail") {
                let (prefix, color) = match prop_str(props, "trend") {
                    Some("up") => ("+", rstui_core::Color::Green),
                    Some("down") => ("", rstui_core::Color::Red),
                    _ => ("~", rstui_core::Color::Gray),
                };
                spans.push((format!(" {prefix}{detail}"), Style::new().fg(color)));
            }
            UiNode::Text {
                spans,
                variant: TextVariant::Body,
                align: Alignment::Left,
                wrap: false,
            }
        }
        "Callout" => {
            let severity = match prop_str(props, "type") {
                Some("warning") => Severity::Warning,
                Some("important") => Severity::Error,
                Some("tip") => Severity::Success,
                _ => Severity::Info,
            };
            let title = prop_str(props, "title");
            let content = prop_str(props, "content").unwrap_or("");
            let body = match title {
                Some(heading) => format!("{heading}: {content}"),
                None => content.to_owned(),
            };
            UiNode::StatusLine {
                severity,
                text: body,
            }
        }
        "Timeline" => timeline(props),
        "TextInput" => UiNode::TextField {
            id: bound_id(node_id, bindings, "value"),
            label: prop_str(props, "label").unwrap_or("").to_owned(),
            value: prop_str(props, "value").unwrap_or("").to_owned(),
            placeholder: prop_str(props, "placeholder").unwrap_or("").to_owned(),
            masked: prop_str(props, "mask").is_some_and(|mask| !mask.is_empty()),
            focused: false,
        },
        "Checkbox" | "Switch" | "Toggle" => UiNode::Checkbox {
            id: bound_id(node_id, bindings, "value"),
            label: prop_str(props, "label").unwrap_or("").to_owned(),
            checked: prop_bool(props, "value") || prop_bool(props, "checked"),
            focused: false,
        },
        "Slider" | "Range" => crate::tree::slider_row(
            &bound_id(node_id, bindings, "value"),
            prop_str(props, "label").unwrap_or(""),
            prop_f64(props, "value").unwrap_or(0.0),
            prop_f64(props, "min").unwrap_or(0.0),
            prop_f64(props, "max").unwrap_or(100.0),
            prop_f64(props, "step").unwrap_or(1.0),
        ),
        "Select" | "MultiSelect" => select(props, node_id, on),
        "ConfirmInput" => {
            let yes = prop_str(props, "yesLabel").unwrap_or("Yes").to_owned();
            let no = prop_str(props, "noLabel").unwrap_or("No").to_owned();
            let mut row = Vec::new();
            if let Some(message) = prop_str(props, "message") {
                row.push(one_styled(
                    format!("{message} "),
                    Style::new().add_modifier(Modifier::BOLD),
                ));
            }
            row.push(UiNode::Button {
                id: format!("{node_id}#confirm"),
                label: yes,
                primary: true,
                disabled: false,
                focused: false,
            });
            row.push(one_styled(" ".to_owned(), Style::new()));
            row.push(UiNode::Button {
                id: format!("{node_id}#deny"),
                label: no,
                primary: false,
                disabled: false,
                focused: false,
            });
            UiNode::Row {
                children: row,
                justify: Justify::Start,
                align: CrossAlign::Stretch,
            }
        }
        "Tabs" => tabs(props, children),
        "Markdown" => UiNode::Markdown(prop_str(props, "text").unwrap_or("").to_owned()),
        // json-render `Button` (upstream: `<button onClick={emit("press")}>
        // {props.label}</button>`). The element key is the hit id, so a
        // click `dispatch(key,"press")`s the element's `on.press`
        // binding — a builtin (`setState`) stays local, a host/custom
        // action round-trips to the agent (`{action,params}`). This was
        // advertised in the catalog but unimplemented (→ a dead
        // `[unsupported: Button]` that never submitted).
        "Button" | "Submit" | "Action" => {
            let variant = prop_str(props, "variant").or_else(|| prop_str(props, "kind"));
            UiNode::Button {
                id: node_id.to_owned(),
                label: prop_str(props, "label")
                    .or_else(|| prop_str(props, "text"))
                    .unwrap_or("Submit")
                    .to_owned(),
                primary: type_name == "Submit"
                    || matches!(variant, Some("primary" | "submit" | "cta")),
                disabled: prop_bool(props, "disabled"),
                focused: false,
            }
        }
        // Unknown component → visible placeholder (progressive degrade).
        other => UiNode::Placeholder(other.to_owned()),
    }
}

/// The interactive node id for a bound control: the binding's write-back
/// pointer if present (so the reducer knows where to write), else the
/// element key. The `#`-suffixed forms route sub-events (confirm/deny).
fn bound_id(
    node_id: &str,
    bindings: &std::collections::BTreeMap<String, String>,
    prop: &str,
) -> String {
    bindings
        .get(prop)
        .cloned()
        .unwrap_or_else(|| node_id.to_owned())
}

/// Project a json-render chart component into a themed
/// [`UiNode::Chart`] by extracting its props and delegating to the
/// shared, format-agnostic [`crate::chart::build_chart`] (so A2UI and
/// json-render parse identical data shapes / palette rules).
fn chart_node(kind: ChartKind, props: &Value, palette: &Palette) -> UiNode {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let height = prop_f64(props, "height")
        .map_or(10, |h| h as u16)
        .clamp(3, 40);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let cols = prop_f64(props, "cols").map_or(0, |c| c as usize);
    crate::chart::build_chart(
        kind,
        prop_value(props, "series"),
        prop_value(props, "data"),
        prop_str(props, "label"),
        prop_str(props, "color").and_then(parse_token),
        height,
        cols,
        palette,
    )
}

fn table(props: &Value) -> UiNode {
    let columns: Vec<(String, String)> = prop_value(props, "columns")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|column| {
                    let object = column.as_object()?;
                    Some((
                        object.get("header")?.as_str()?.to_owned(),
                        object.get("key")?.as_str()?.to_owned(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let rows = prop_value(props, "rows")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if columns.is_empty() {
        return UiNode::Placeholder("Table".to_owned());
    }

    let header = UiNode::Text {
        spans: columns
            .iter()
            .map(|(header, _)| {
                (
                    format!("{header:<14}"),
                    Style::new().add_modifier(Modifier::BOLD),
                )
            })
            .collect(),
        variant: TextVariant::Body,
        align: Alignment::Left,
        wrap: false,
    };
    let mut grid = vec![header];
    for row in &rows {
        let spans = columns
            .iter()
            .map(|(_, key)| {
                let cell = row
                    .as_object()
                    .and_then(|object| object.get(key))
                    .map_or_else(|| "—".to_owned(), coerce_to_string);
                (format!("{cell:<14}"), Style::new())
            })
            .collect();
        grid.push(UiNode::Text {
            spans,
            variant: TextVariant::Body,
            align: Alignment::Left,
            wrap: false,
        });
    }
    UiNode::Card {
        title: None,
        child: Box::new(UiNode::Column {
            children: grid,
            justify: Justify::Start,
            align: CrossAlign::Stretch,
        }),
    }
}

fn list(props: &Value) -> UiNode {
    let items = prop_value(props, "items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let ordered = prop_bool(props, "ordered");
    let bullet = prop_str(props, "bulletChar").unwrap_or("•").to_owned();
    let children = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let marker = if ordered {
                format!("{}. ", index + 1)
            } else {
                format!("{bullet} ")
            };
            UiNode::Text {
                spans: vec![
                    (marker, Style::new().add_modifier(Modifier::DIM)),
                    (coerce_to_string(item), Style::new()),
                ],
                variant: TextVariant::Body,
                align: Alignment::Left,
                wrap: false,
            }
        })
        .collect();
    UiNode::Column {
        children,
        justify: Justify::Start,
        align: CrossAlign::Stretch,
    }
}

fn timeline(props: &Value) -> UiNode {
    let items = prop_value(props, "items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let children = items
        .iter()
        .map(|item| {
            let object = item.as_object();
            let title = object
                .and_then(|map| map.get("title"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let date = object
                .and_then(|map| map.get("date"))
                .and_then(Value::as_str);
            let (dot, color) = match object
                .and_then(|map| map.get("status"))
                .and_then(Value::as_str)
            {
                Some("completed") => ('●', rstui_core::Color::Green),
                Some("current") => ('◆', rstui_core::Color::Cyan),
                _ => ('○', rstui_core::Color::Gray),
            };
            let mut spans = vec![
                (format!("{dot} "), Style::new().fg(color)),
                (title.to_owned(), Style::new().add_modifier(Modifier::BOLD)),
            ];
            if let Some(date) = date {
                spans.push((
                    format!("  {date}"),
                    Style::new().add_modifier(Modifier::DIM),
                ));
            }
            UiNode::Text {
                spans,
                variant: TextVariant::Body,
                align: Alignment::Left,
                wrap: false,
            }
        })
        .collect();
    UiNode::Column {
        children,
        justify: Justify::Start,
        align: CrossAlign::Stretch,
    }
}

/// `Select`/`MultiSelect` → a column of [`UiNode::Button`]s (one per
/// option), with the selected option(s) accented. Each button routes a
/// `select:<value>` sub-event so the reducer can apply the bound write.
fn select(props: &Value, node_id: &str, _on: &serde_json::Map<String, Value>) -> UiNode {
    let options = prop_value(props, "options")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let selected_one = prop_str(props, "value").map(str::to_owned);
    let selected_many: Vec<String> = prop_value(props, "value")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let label = prop_str(props, "label").map(str::to_owned);

    let mut children = Vec::new();
    if let Some(name) = label {
        children.push(one_styled(
            format!("{name}:"),
            Style::new().add_modifier(Modifier::BOLD),
        ));
    }
    for option in &options {
        let Some(object) = option.as_object() else {
            continue;
        };
        let value = object.get("value").and_then(Value::as_str).unwrap_or("");
        let text = object
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or(value)
            .to_owned();
        let is_selected =
            selected_one.as_deref() == Some(value) || selected_many.iter().any(|v| v == value);
        children.push(UiNode::Button {
            id: format!("{node_id}#select:{value}"),
            label: if is_selected {
                format!("[x] {text}")
            } else {
                format!("[ ] {text}")
            },
            primary: is_selected,
            disabled: false,
            focused: false,
        });
    }
    UiNode::Column {
        children,
        justify: Justify::Start,
        align: CrossAlign::Stretch,
    }
}

/// `Tabs` → a header row of the tab labels (active accented) above the
/// child content (the reference renders children below the bar; `visible`
/// conditions on children gate the active tab's content).
fn tabs(props: &Value, children: Vec<UiNode>) -> UiNode {
    let tabs = prop_value(props, "tabs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let active = prop_str(props, "value").map(str::to_owned);
    let header_spans = tabs
        .iter()
        .filter_map(|tab| {
            let object = tab.as_object()?;
            let value = object.get("value")?.as_str()?;
            let label = object.get("label")?.as_str()?;
            let is_active = active.as_deref() == Some(value);
            let style = if is_active {
                Style::new()
                    .fg(rstui_core::Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::new().add_modifier(Modifier::DIM)
            };
            Some((format!("{label}  "), style))
        })
        .collect::<Vec<_>>();
    let header = UiNode::Text {
        spans: header_spans,
        variant: TextVariant::Body,
        align: Alignment::Left,
        wrap: false,
    };
    let mut column = vec![header];
    column.extend(children);
    UiNode::Column {
        children: column,
        justify: Justify::Start,
        align: CrossAlign::Stretch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jsonrender::directives::DirectiveRegistry;
    use crate::jsonrender::expr::ComputedFn;
    use crate::jsonrender::spec::spec_from_value;
    use crate::value::DataModel;
    use serde_json::json;

    fn project_json(spec: &Value, state: Value) -> UiNode {
        let model = DataModel::from_root(state);
        let functions: std::collections::BTreeMap<String, ComputedFn> =
            std::collections::BTreeMap::new();
        let registry = DirectiveRegistry::with_builtins();
        let scope = ResolveScope::new(&model, &functions, &registry);
        project(&spec_from_value(spec), &scope, Loading(false))
    }

    #[test]
    fn box_text_and_heading_project() {
        let node = project_json(
            &json!({
                "root": "root",
                "elements": {
                    "root": { "type": "Box", "props": { "flexDirection": "column" }, "children": ["h", "t"] },
                    "h": { "type": "Heading", "props": { "text": "Title", "level": "h1" } },
                    "t": { "type": "Text", "props": { "text": "Body", "bold": true } },
                },
            }),
            json!({}),
        );
        assert_eq!(node.to_plain(), "Title Body");
        match node {
            UiNode::Column { children, .. } => {
                assert!(matches!(
                    children[0],
                    UiNode::Text {
                        variant: TextVariant::H1,
                        ..
                    }
                ));
            }
            other => panic!("expected Column, got {other:?}"),
        }
    }

    #[test]
    fn reversed_boxes_pack_at_the_opposite_edge_and_preserve_control_order() {
        for (dir, main) in [("row-reverse", true), ("column-reverse", false)] {
            for (requested, expected) in [
                ("flex-start", Justify::End),
                ("flex-end", Justify::Start),
                ("space-evenly", Justify::SpaceEvenly),
            ] {
                let node = project_json(
                    &json!({
                        "root":"box","elements":{
                            "box":{"type":"Box","props":{"flexDirection":dir,"justifyContent":requested},"children":["a","b"]},
                            "a":{"type":"Text","props":{"text":"First"}},
                            "b":{"type":"Text","props":{"text":"Last"}}
                        }
                    }),
                    json!({}),
                );
                assert_eq!(node.to_plain(), "Last First");
                assert_eq!(matches!(&node, UiNode::Row { .. }), main);
                assert!(
                    matches!(node,UiNode::Row{justify,..}|UiNode::Column{justify,..} if justify==expected)
                );
            }
        }
    }

    #[test]
    fn state_binding_and_visibility_drive_projection() {
        let spec = json!({
            "root": "root",
            "elements": {
                "root": { "type": "Box", "children": ["msg", "hidden"] },
                "msg": { "type": "Text", "props": { "text": { "$state": "/greeting" } } },
                "hidden": {
                    "type": "Text",
                    "props": { "text": "secret" },
                    "visible": { "$state": "/show", "eq": true },
                },
            },
        });
        let visible = project_json(&spec, json!({ "greeting": "Hi Ada", "show": false }));
        assert_eq!(visible.to_plain(), "Hi Ada");
        assert_eq!(visible.measure_height(40), 1);
        let shown = project_json(&spec, json!({ "greeting": "Hey", "show": true }));
        assert_eq!(shown.to_plain(), "Hey secret");
    }

    #[test]
    fn repeat_renders_children_per_item_with_item_scope() {
        let node = project_json(
            &json!({
                "root": "list",
                "elements": {
                    "list": { "type": "Box", "repeat": { "statePath": "/todos" }, "children": ["row"] },
                    "row": { "type": "Text", "props": { "text": { "$template": "#${/n} ${title}" } } },
                },
            }),
            json!({ "n": 9, "todos": [{ "title": "a" }, { "title": "b" }] }),
        );
        assert_eq!(node.to_plain(), "#9 a #9 b");
    }

    #[test]
    fn unknown_component_and_missing_child_degrade_not_panic() {
        let node = project_json(
            &json!({
                "root": "root",
                "elements": {
                    "root": { "type": "Box", "children": ["weird", "ghost"] },
                    "weird": { "type": "QuantumWidget", "props": {} },
                },
            }),
            json!({}),
        );
        let plain = node.to_plain();
        assert!(plain.contains("[unsupported: QuantumWidget]"), "{plain}");
        assert!(plain.contains("[unsupported: Missing: ghost]"), "{plain}");
    }

    #[test]
    fn interactive_textinput_carries_bind_writeback_pointer() {
        let node = project_json(
            &json!({
                "root": "f",
                "elements": {
                    "f": {
                        "type": "TextInput",
                        "props": { "label": "Email", "value": { "$bindState": "/form/email" } },
                    },
                },
            }),
            json!({ "form": { "email": "a@b.c" } }),
        );
        match node {
            UiNode::TextField {
                id, label, value, ..
            } => {
                assert_eq!(id, "/form/email"); // write-back pointer
                assert_eq!(label, "Email");
                assert_eq!(value, "a@b.c");
            }
            other => panic!("expected TextField, got {other:?}"),
        }
    }

    #[test]
    fn empty_root_is_a_total_placeholder() {
        let node = project_json(&json!({ "elements": {} }), json!({}));
        assert!(matches!(node, UiNode::Placeholder(text) if text.is_empty()));
    }

    #[test]
    fn repeated_children_stop_at_the_budget_and_cycles_do_not_hide_siblings() {
        let model = DataModel::from_root(json!({"values":[{"v":1},{"v":2},{"v":3}]}));
        let functions = std::collections::BTreeMap::new();
        let registry = DirectiveRegistry::with_builtins();
        let scope = ResolveScope::new(&model, &functions, &registry);
        let repeated = spec_from_value(&json!({
            "root":"root","elements":{
                "root":{"type":"Box","repeat":{"statePath":"/values"},"children":["item"]},
                "item":{"type":"Text","props":{"text":{"$template":"${v}"}}}
            }
        }));
        let project =
            |count| project_with_limit(&repeated, &scope, Loading(false), count).to_plain();
        assert_eq!(project(0), "[unsupported: projection limit]");
        assert_eq!(project(3), "1 2 [unsupported: projection limit]");
        assert_eq!(project(4), "1 2 3");

        let cyclic = spec_from_value(&json!({
            "root":"root","elements":{
                "root":{"type":"Box","children":["root","ok","root","ok"]},
                "ok":{"type":"Text","props":{"text":"ready"}}
            }
        }));
        assert_eq!(
            project_with_limit(&cyclic, &scope, Loading(false), 5).to_plain(),
            "[unsupported: cycle] ready [unsupported: cycle] ready"
        );
    }

    #[test]
    fn cyclic_children_degrade_to_placeholder_not_overflow() {
        // a → b → a … : the recursion guard caps it.
        let node = project_json(
            &json!({
                "root": "a",
                "elements": {
                    "a": { "type": "Box", "children": ["b"] },
                    "b": { "type": "Box", "children": ["a"] },
                },
            }),
            json!({}),
        );
        assert!(node.to_plain().contains("[unsupported: cycle]"));
    }
}
