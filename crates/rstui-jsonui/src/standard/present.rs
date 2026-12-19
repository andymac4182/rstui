//! Map core component references and repeated children to the existing
//! terminal controls. This work runs when the model changes, not on draw.
use super::{
    Error, Surface, Value, delta,
    expression::{Eval, Scope},
};
use crate::tree::{ChartKind, CrossAlign, Justify, TextVariant, UiNode};
use rstui_core::{Alignment, RequestId, Style};

/// Resolved presentation and interactive controls for a single generation.
#[derive(Debug)]
pub struct Projection {
    tree: UiNode,
    controls: Vec<Control>,
    version: RequestId,
}

impl Projection {
    /// Reuse this tree and a prepared hit map while its model is current.
    #[must_use]
    pub fn tree(&self) -> &UiNode {
        &self.tree
    }
    /// Change only the focus indicator. Reuse the existing hit-map storage.
    pub fn set_focus(&mut self, id: Option<&str>) {
        self.tree.set_focus(id);
    }

    /// Set the viewport offset in terminal rows. A tree without a scroll
    /// root is wrapped once. Later moves reuse the wrapper and controls.
    pub fn scroll_to(&mut self, rows: u16) {
        if let UiNode::Scroll { offset, .. } = &mut self.tree {
            *offset = rows;
        } else {
            let child = Box::new(std::mem::take(&mut self.tree));
            self.tree = UiNode::Scroll {
                child,
                offset: rows,
            };
        }
    }

    /// Visible controls in document order, including repeated instances.
    #[must_use]
    pub fn controls(&self) -> &[Control] {
        &self.controls
    }
    /// Resolve a hit id from this projection.
    #[must_use]
    pub fn control(&self, id: &str) -> Option<&Control> {
        self.controls
            .get(id.strip_prefix("st:")?.parse::<usize>().ok()?)
            .filter(|c| c.id == id)
    }
}

#[derive(Debug)]
pub(super) enum Input {
    Press,
    Edit,
    Toggle,
    Choice(Value, bool),
    Step(f64, f64, f64),
    Link(String),
    Select(String, usize),
}

/// An interaction target. `id` is local to the projection. The original
/// component id and the absolute item path survive repeated templates.
#[derive(Debug)]
pub struct Control {
    pub(super) id: String,
    pub(super) component: String,
    pub(super) scope: Scope,
    pub(super) path: Option<String>,
    pub(super) input: Input,
    pub(super) event: Option<String>,
    pub(super) enabled: bool,
}
impl Control {
    /// Id corresponding to the control's hit rectangle.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }
    /// Component name in the wire document.
    #[must_use]
    pub fn component_id(&self) -> &str {
        &self.component
    }
    /// The current template instance's pointer or `""` at the root.
    #[must_use]
    pub fn scope(&self) -> &str {
        &self.scope.path
    }
    /// A writable pointer only for an explicit two-way binding.
    #[must_use]
    pub fn binding(&self) -> Option<&str> {
        self.path.as_deref()
    }
    /// Whether the control was active in this projection.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.enabled
    }
}

impl Surface {
    /// Rebuild the view on a model change. Missing components render a
    /// placeholder while their definitions are still arriving.
    #[must_use]
    pub fn project(&self) -> Projection {
        self.project_focused(None)
    }

    /// Apply the focus indicator to a hit id in a stable projection.
    #[must_use]
    pub fn project_focused(&self, focused: Option<&str>) -> Projection {
        let mut build = Builder {
            surface: self,
            focused,
            controls: Vec::new(),
            left: 5000,
        };
        let mut children = Vec::new();
        match self.document().get("root") {
            Some(root) => build.children(root, &Scope::default(), &mut children, 0),
            None => children.push(UiNode::Placeholder("Waiting for a root component".into())),
        }
        Projection {
            tree: column(children),
            controls: build.controls,
            version: self.version,
        }
    }

    /// Check before reusing the projection or offering its actions.
    #[must_use]
    pub fn current(&self, presentation: &Projection) -> bool {
        self.version == presentation.version
    }
}

fn column(mut children: Vec<UiNode>) -> UiNode {
    if children.len() == 1 {
        return children.swap_remove(0);
    }
    UiNode::Column {
        children,
        justify: Justify::Start,
        align: CrossAlign::Stretch,
    }
}
fn text(content: String, variant: TextVariant) -> UiNode {
    UiNode::Text {
        spans: vec![(content, Style::new())],
        variant,
        align: Alignment::Left,
        wrap: true,
    }
}
struct Builder<'a> {
    surface: &'a Surface,
    focused: Option<&'a str>,
    controls: Vec<Control>,
    left: usize,
}

impl Builder<'_> {
    fn children(&mut self, source: &Value, scope: &Scope, nodes: &mut Vec<UiNode>, depth: usize) {
        if self.left == 0 {
            return;
        }
        self.left -= 1;
        if depth >= 48 || self.left == 0 {
            nodes.push(UiNode::Placeholder("Truncated component tree".into()));
            return;
        }
        match source {
            Value::String(id) => {
                let entry = &self.surface.document()["components"][id];
                let eval = Eval {
                    data: self.surface.data(),
                    scope,
                    strict: self.surface.strict(),
                };
                if let Some(show) = entry.get("visible") {
                    if !eval.condition(show).unwrap_or(false) {
                        return;
                    }
                }
                let count = self.controls.len();
                match self.component(id, entry, &eval, depth + 1) {
                    Ok(node) => nodes.push(node),
                    Err(_) => {
                        self.controls.truncate(count);
                        nodes.push(UiNode::Placeholder(format!("Unsupported component {id}")));
                    }
                }
            }
            Value::Array(list) => {
                for child in list {
                    if self.left == 0 {
                        break;
                    }
                    self.children(child, scope, nodes, depth + 1);
                }
            }
            Value::Object(rule) if rule.contains_key("each") => {
                let Some(each) = rule.get("each").and_then(Value::as_str) else {
                    return;
                };
                let Some(template) = rule.get("template") else {
                    return;
                };
                let Ok(path) = scope.pointer(each, None) else {
                    return;
                };
                let Ok(Value::Array(items)) = delta::read(self.surface.data(), &path) else {
                    return;
                };
                let alias = rule.get("as").and_then(Value::as_str);
                for i in 0..items.len() {
                    if self.left == 0 {
                        break;
                    }
                    let next = scope.child(format!("{path}/{i}"), alias);
                    self.children(template, &next, nodes, depth + 1);
                }
            }
            Value::Object(rule) if rule.contains_key("$bind") => {
                if let Ok(path) = scope.binding(source) {
                    if let Ok(bound) = delta::read(self.surface.data(), &path) {
                        // Bound data may select component names, never new
                        // template or expression definitions.
                        match bound {
                            Value::String(_) => self.children(bound, scope, nodes, depth + 1),
                            Value::Array(ids) => {
                                for id in ids.iter().take(self.left) {
                                    if id.is_string() {
                                        self.children(id, scope, nodes, depth + 1);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn body(&mut self, entry: &Value, scope: &Scope, depth: usize) -> Vec<UiNode> {
        let mut children = Vec::new();
        let slot = &entry["slots"];
        for list in [
            slot.get("header"),
            entry.get("children"),
            slot.get("child"),
            slot.get("body"),
            slot.get("content"),
            slot.get("actions"),
            slot.get("footer"),
        ]
        .into_iter()
        .flatten()
        {
            self.children(list, scope, &mut children, depth);
        }
        children
    }

    fn target(
        &mut self,
        id: &str,
        entry: &Value,
        eval: &Eval<'_>,
        input: Input,
        disabled: bool,
    ) -> ControlId {
        let value = &entry["props"]["value"];
        let path = if value["twoWay"] == true {
            eval.scope.binding(value).ok()
        } else {
            None
        };
        let events = if matches!(input, Input::Press | Input::Link(_)) {
            &["press", "action", "click", "submit"][..]
        } else {
            &["change", "input", "select"][..]
        };
        let event = events
            .iter()
            .find(|key| entry["handlers"].get(**key).is_some())
            .map(|key| (*key).into());
        let local =
            matches!(input, Input::Select(..)) || path.is_some() && !matches!(input, Input::Press);
        let enabled = !self.surface.status().ended()
            && !disabled
            && (local || event.is_some() || matches!(input, Input::Link(_)));
        let name = format!("st:{}", self.controls.len());
        let focused = self.focused == Some(&name);
        self.controls.push(Control {
            id: name.clone(),
            component: id.into(),
            scope: eval.scope.clone(),
            input,
            event,
            path,
            enabled,
        });
        ControlId {
            name,
            enabled,
            focused,
        }
    }

    fn chooser(
        &mut self,
        id: &str,
        entry: &Value,
        eval: &Eval<'_>,
        depth: usize,
        disabled: bool,
    ) -> Result<UiNode, Error> {
        let scope = eval.scope;
        let key = format!("{}:{id}{}", id.len(), scope.path);
        let current = self.surface.selections.get(&key).copied().unwrap_or(0);
        let mut nodes = Vec::new();
        if entry["type"] == "Modal" {
            let mut trigger = Vec::new();
            let before = self.controls.len();
            self.children(&entry["slots"]["trigger"], scope, &mut trigger, depth);
            self.controls.truncate(before);
            let open = current != 0;
            let label = if open {
                "Close".into()
            } else {
                column(trigger).to_plain()
            };
            let t = self.target(
                id,
                entry,
                eval,
                Input::Select(key, usize::from(!open)),
                disabled,
            );
            nodes.push(UiNode::Button {
                id: t.name,
                label,
                disabled: !t.enabled,
                focused: t.focused,
                primary: open,
            });
            if open {
                let mut content = Vec::new();
                self.children(&entry["slots"]["content"], scope, &mut content, depth);
                nodes.push(UiNode::Card {
                    title: None,
                    child: Box::new(column(content)),
                });
            }
        } else {
            let tabs = entry["props"]["tabs"]
                .as_array()
                .filter(|v| !v.is_empty())
                .ok_or(Error::Malformed)?;
            let selected = current.min(tabs.len() - 1);
            let mut headers = Vec::new();
            for (i, tab) in tabs.iter().enumerate() {
                if self.left == 0 {
                    break;
                }
                self.left -= 1;
                let label = eval.text(&tab["title"])?;
                let t = self.target(id, entry, eval, Input::Select(key.clone(), i), disabled);
                headers.push(UiNode::Button {
                    id: t.name,
                    label,
                    disabled: !t.enabled,
                    focused: t.focused,
                    primary: i == selected,
                });
            }
            nodes.push(UiNode::Row {
                children: headers,
                justify: Justify::Start,
                align: CrossAlign::Center,
            });
            let item = &tabs[selected]["child"];
            self.children(item.get("$child").unwrap_or(item), scope, &mut nodes, depth);
        }
        Ok(column(nodes))
    }

    fn component(
        &mut self,
        id: &str,
        entry: &Value,
        eval: &Eval<'_>,
        depth: usize,
    ) -> Result<UiNode, Error> {
        let kind = entry["type"].as_str().ok_or(Error::Malformed)?;
        let props = &entry["props"];
        let label = |field: &str| -> Result<String, Error> {
            props
                .get(field)
                .map(|v| eval.text(v))
                .unwrap_or_else(|| Ok(String::new()))
        };
        let disabled = props
            .get("disabled")
            .map(|v| eval.condition(v))
            .transpose()?
            .unwrap_or(false);
        let scope = eval.scope;
        let node = match kind {
            "Column" | "Row" | "List" | "Form" | "Stack" | "Card" | "Scroll" => {
                let children = self.body(entry, scope, depth);
                let justify = match props["justify"].as_str() {
                    Some("center") => Justify::Center,
                    Some("end") => Justify::End,
                    Some("spaceBetween") => Justify::SpaceBetween,
                    Some("spaceAround") => Justify::SpaceAround,
                    Some("spaceEvenly") => Justify::SpaceEvenly,
                    Some("stretch") => Justify::Stretch,
                    _ => Justify::Start,
                };
                let align = match props["align"].as_str() {
                    Some("start") => CrossAlign::Start,
                    Some("center") => CrossAlign::Center,
                    Some("end") => CrossAlign::End,
                    _ => CrossAlign::Stretch,
                };
                match kind {
                    "Row" => UiNode::Row {
                        children,
                        justify,
                        align,
                    },
                    "Card" => UiNode::Card {
                        title: props.get("title").map(|v| eval.text(v)).transpose()?,
                        child: Box::new(column(children)),
                    },
                    "Stack" => UiNode::Stack(children),
                    "Scroll" => UiNode::Scroll {
                        child: Box::new(column(children)),
                        offset: props["offset"]
                            .as_u64()
                            .unwrap_or(0)
                            .min(u64::from(u16::MAX)) as u16,
                    },
                    _ => UiNode::Column {
                        children,
                        justify,
                        align,
                    },
                }
            }
            "Text" | "Heading" | "Markdown" => {
                let value = label("text")?;
                let style = match props["variant"].as_str() {
                    Some("h1") => TextVariant::H1,
                    Some("h2") => TextVariant::H2,
                    Some("h3") => TextVariant::H3,
                    Some("h4" | "h5") => TextVariant::H4,
                    Some("caption") => TextVariant::Caption,
                    _ if kind == "Heading" => TextVariant::H2,
                    _ => TextVariant::Body,
                };
                if kind == "Markdown" {
                    UiNode::Markdown(value)
                } else {
                    text(value, style)
                }
            }
            "Divider" => UiNode::Divider {
                vertical: props["axis"] == "vertical",
                label: None,
            },
            "Spacer" => UiNode::Spacer,
            "Tabs" | "Modal" => self.chooser(id, entry, eval, depth, disabled)?,
            "Button" | "Link" => {
                let mut caption = label("label")?;
                if caption.is_empty() {
                    let before = self.controls.len();
                    caption = column(self.body(entry, scope, depth)).to_plain();
                    self.controls.truncate(before);
                }
                let link = kind == "Link";
                let input = if link {
                    Input::Link(label("href")?)
                } else {
                    Input::Press
                };
                let checks = eval.checks(entry);
                let t = self.target(id, entry, eval, input, disabled || !checks);
                if link && t.enabled {
                    UiNode::Link {
                        id: t.name,
                        label: caption,
                        href: label("href")?,
                        focused: t.focused,
                    }
                } else {
                    UiNode::Button {
                        id: t.name,
                        label: caption,
                        disabled: !t.enabled,
                        focused: t.focused,
                        primary: props["variant"] == "primary",
                    }
                }
            }
            "TextField" | "Input" | "DateTimeInput" => {
                let t = self.target(id, entry, eval, Input::Edit, disabled);
                let masked = props["variant"] == "obscured" || props["type"] == "password";
                let caption = label("label")?;
                let value = label("value")?;
                if t.enabled {
                    UiNode::TextField {
                        id: t.name,
                        label: caption,
                        value,
                        placeholder: label("placeholder")?,
                        masked,
                        focused: t.focused,
                    }
                } else {
                    text(
                        format!("{caption} {}", if masked { "••••" } else { &value }),
                        TextVariant::Caption,
                    )
                }
            }
            "CheckBox" | "Checkbox" | "Switch" => {
                let t = self.target(id, entry, eval, Input::Toggle, disabled);
                let checked = eval.condition(&props["value"])?;
                t.check(label("label")?, checked)
            }
            "ChoicePicker" => {
                let chosen = eval.eval(&props["value"])?;
                let multiple = props["variant"] == "multipleSelection";
                let mut rows = Vec::new();
                for option in props["options"].as_array().ok_or(Error::Malformed)? {
                    if self.left == 0 {
                        break;
                    }
                    self.left -= 1;
                    let value = eval.eval(&option["value"])?.into_owned();
                    let checked =
                        *chosen == value || chosen.as_array().is_some_and(|a| a.contains(&value));
                    let t = self.target(id, entry, eval, Input::Choice(value, multiple), disabled);
                    rows.push(t.check(eval.text(&option["label"])?, checked));
                }
                column(rows)
            }
            "Slider" => {
                let bound = eval.eval(&props["value"])?;
                let min = props["min"].as_f64().unwrap_or(0.0);
                let max = props["max"].as_f64().unwrap_or(100.0);
                if min > max {
                    return Err(Error::Malformed);
                }
                let step = props["step"].as_f64().filter(|n| *n > 0.0).unwrap_or(1.0);
                let value = bound.as_f64().unwrap_or(min);
                let mut children = vec![text(
                    format!("{} {value}", label("label")?),
                    TextVariant::Body,
                )];
                for (amount, sign) in [(-step, "−"), (step, "+")] {
                    let t = self.target(id, entry, eval, Input::Step(amount, min, max), disabled);
                    children.push(UiNode::Button {
                        id: t.name,
                        label: sign.into(),
                        disabled: !t.enabled,
                        focused: t.focused,
                        primary: false,
                    });
                }
                UiNode::Row {
                    children,
                    justify: Justify::Start,
                    align: CrossAlign::Center,
                }
            }
            "Image" | "Video" | "AudioPlayer" | "Icon" => UiNode::Media {
                kind: kind.into(),
                alt: label("description")?,
            },
            "LineChart" | "BarChart" | "PieChart" | "AreaChart" | "Sparkline" => {
                let chart = match kind {
                    "BarChart" => ChartKind::Bar,
                    "PieChart" => ChartKind::Pie,
                    "AreaChart" => ChartKind::Area,
                    "Sparkline" => ChartKind::Sparkline,
                    _ => ChartKind::Line,
                };
                let series = eval.eval(&props["series"])?;
                let data = eval.eval(&props["data"])?;
                crate::chart::build_chart(
                    chart,
                    Some(&series),
                    Some(&data),
                    None,
                    None,
                    8,
                    1,
                    &crate::color::Palette::ANSI,
                )
            }
            _ => UiNode::Placeholder(kind.to_owned()),
        };
        Ok(node)
    }
}

struct ControlId {
    name: String,
    enabled: bool,
    focused: bool,
}
impl ControlId {
    fn check(self, label: String, checked: bool) -> UiNode {
        if self.enabled {
            UiNode::Checkbox {
                id: self.name,
                label,
                checked,
                focused: self.focused,
            }
        } else {
            text(
                format!("[{}] {label}", if checked { "x" } else { " " }),
                TextVariant::Caption,
            )
        }
    }
}
