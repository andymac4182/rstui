//! Flowchart source stays borrowed during drawing, placement and hit testing.
//! Only the public inspection API turns this view into an owned graph.
use super::{
    ClassDef, Direction, Edge, EdgeKind, MermaidError, MermaidGraph, Node, NodeStyle, Shape,
    Subgraph, css_color, strip_comment,
};
use crate::inline_vec::InlineVec;

/// A bare subgraph title doubles as an identifier, with whitespace mapped
/// to underscores. Keep the source slice even in that case.
#[derive(Clone, Copy, Default)]
pub(super) struct Key<'a> {
    text: &'a str,
    normalize: bool,
}

impl<'a> From<&'a str> for Key<'a> {
    fn from(text: &'a str) -> Self {
        Self {
            text,
            normalize: false,
        }
    }
}

impl Key<'_> {
    fn chars(&self) -> impl Iterator<Item = char> + '_ {
        self.text.chars().map(|c| {
            if self.normalize && c.is_whitespace() {
                '_'
            } else {
                c
            }
        })
    }

    pub(super) fn owned(self) -> String {
        if self.normalize {
            self.chars().collect()
        } else {
            self.text.to_owned()
        }
    }
}

impl PartialEq for Key<'_> {
    fn eq(&self, other: &Self) -> bool {
        if self.normalize || other.normalize {
            self.chars().eq(other.chars())
        } else {
            self.text == other.text
        }
    }
}

#[derive(Default)]
pub(super) struct Vertex<'a> {
    pub(super) id: &'a str,
    pub(super) label: &'a str,
    pub(super) shape: Shape,
    class: Option<&'a str>,
    pub(super) style: NodeStyle,
}

#[derive(Default)]
pub(super) struct Arc<'a> {
    pub(super) from: &'a str,
    pub(super) to: &'a str,
    pub(super) label: Option<&'a str>,
    pub(super) kind: EdgeKind,
}

#[derive(Default)]
pub(super) struct Cluster<'a> {
    pub(super) id: Key<'a>,
    pub(super) title: &'a str,
    pub(super) members: InlineVec<Key<'a>, 8>,
    pub(super) parent: Option<Key<'a>>,
}

#[derive(Default)]
pub(super) struct Flow<'a> {
    pub(super) direction: Direction,
    pub(super) nodes: InlineVec<Vertex<'a>, 32>,
    pub(super) edges: InlineVec<Arc<'a>, 48>,
    pub(super) subgraphs: InlineVec<Cluster<'a>, 8>,
    class_defs: InlineVec<(&'a str, NodeStyle), 8>,
    pub(super) clicks: InlineVec<(&'a str, &'a str), 12>,
}

impl<'a> Flow<'a> {
    pub(super) fn index_of(&self, id: &str) -> Option<usize> {
        self.nodes.iter().position(|node| node.id == id)
    }

    pub(super) fn cluster(&self, id: Key<'_>) -> Option<usize> {
        self.subgraphs.iter().position(|cluster| cluster.id == id)
    }

    fn class_def(&self, name: &str) -> Option<NodeStyle> {
        self.class_defs.iter().find(|c| c.0 == name).map(|c| c.1)
    }

    /// Public graphs already have their node styles resolved.
    pub(super) fn borrow(graph: &'a MermaidGraph) -> Self {
        Self {
            direction: graph.direction,
            nodes: graph
                .nodes
                .iter()
                .map(|n| Vertex {
                    id: &n.id,
                    label: &n.label,
                    shape: n.shape,
                    class: n.class.as_deref(),
                    style: n.style,
                })
                .collect(),
            edges: graph
                .edges
                .iter()
                .map(|e| Arc {
                    from: &e.from,
                    to: &e.to,
                    label: e.label.as_deref(),
                    kind: e.kind,
                })
                .collect(),
            subgraphs: graph
                .subgraphs
                .iter()
                .map(|sg| Cluster {
                    id: sg.id.as_str().into(),
                    title: &sg.title,
                    members: sg.members.iter().map(|m| m.as_str().into()).collect(),
                    parent: sg.parent.as_deref().map(Key::from),
                })
                .collect(),
            class_defs: InlineVec::default(),
            clicks: graph
                .clicks
                .iter()
                .map(|(id, href)| (id.as_str(), href.as_str()))
                .collect(),
        }
    }

    pub(super) fn owned(&self) -> MermaidGraph {
        MermaidGraph {
            direction: self.direction,
            nodes: self
                .nodes
                .iter()
                .map(|n| Node {
                    id: n.id.into(),
                    label: n.label.into(),
                    shape: n.shape,
                    class: n.class.map(str::to_owned),
                    style: n.style,
                })
                .collect(),
            edges: self
                .edges
                .iter()
                .map(|e| Edge {
                    from: e.from.into(),
                    to: e.to.into(),
                    label: e.label.map(str::to_owned),
                    kind: e.kind,
                })
                .collect(),
            subgraphs: self
                .subgraphs
                .iter()
                .map(|sg| Subgraph {
                    id: sg.id.owned(),
                    title: sg.title.into(),
                    members: sg.members.iter().map(|m| m.owned()).collect(),
                    parent: sg.parent.map(Key::owned),
                })
                .collect(),
            class_defs: self
                .class_defs
                .iter()
                .map(|&(name, style)| ClassDef {
                    name: name.into(),
                    style,
                })
                .collect(),
            clicks: self
                .clicks
                .iter()
                .map(|&(id, href)| (id.into(), href.into()))
                .collect(),
        }
    }

    /// Iterative, source order traversal. A repeated cluster may be a
    /// back edge in hand-constructed graphs or a self-referencing title.
    pub(super) fn members(&self, start: usize, mut visit: impl FnMut(Key<'a>)) {
        let mut visited = InlineVec::<_, 8>::filled(false, self.subgraphs.len());
        let mut stack = InlineVec::<_, 8>::default();
        stack.push((start, 0usize));
        visited[start] = true;
        while let Some((index, next)) = stack.last_mut() {
            let Some(&key) = self.subgraphs[*index].members.get(*next) else {
                stack.pop();
                continue;
            };
            *next += 1;
            if let Some(child) = self.cluster(key) {
                if !visited[child] {
                    visited[child] = true;
                    stack.push((child, 0));
                }
            } else {
                visit(key);
            }
        }
    }
}

/// Parses `src` into a borrowed graph: a header line then line-oriented
/// node/edge/subgraph/directive statements. Lenient — an unparseable
/// statement line is skipped.
pub(super) fn parse(src: &str) -> Result<Flow<'_>, MermaidError> {
    let mut lines = src
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .map(strip_comment)
        .filter(|l| !l.trim().is_empty());

    let header = lines.next().ok_or(MermaidError::MissingHeader)?;
    let direction = parse_header(header.trim()).ok_or(MermaidError::MissingHeader)?;

    let mut graph = Flow {
        direction,
        ..Flow::default()
    };
    // The stack of open `subgraph` ids; a node declared while the stack is
    // non-empty joins the innermost cluster.
    let mut cluster_stack = InlineVec::default();
    for line in lines {
        parse_statement(line.trim(), &mut graph, &mut cluster_stack);
    }
    apply_classes(&mut graph);
    if graph.nodes.is_empty() {
        return Err(MermaidError::EmptyGraph);
    }
    Ok(graph)
}

/// Parses the `graph`/`flowchart <DIR>` header into a [`Direction`], or
/// `None` if the line is not a recognised header.
fn parse_header(line: &str) -> Option<Direction> {
    let rest = line
        .strip_prefix("graph")
        .or_else(|| line.strip_prefix("flowchart"))?;
    // The keyword must be a whole word: `graphic` is not `graph`.
    if !rest.is_empty() && !rest.starts_with(|c: char| c.is_whitespace()) {
        return None;
    }
    let dir = rest.trim();
    Some(match dir {
        "" | "TD" | "TB" => Direction::TopDown,
        "LR" => Direction::LeftRight,
        "BT" => Direction::BottomTop,
        "RL" => Direction::RightLeft,
        // An unknown suffix is treated as the default rather than rejected,
        // so a future direction does not make the whole diagram an error.
        _ => Direction::TopDown,
    })
}

/// Parses one statement line: a `subgraph`/`end`, a `classDef`/`class`/
/// `style`/`click` directive, a chain of one or more edges, or a lone node
/// declaration. Unparseable input is ignored.
fn parse_statement<'a>(
    line: &'a str,
    graph: &mut Flow<'a>,
    cluster_stack: &mut InlineVec<Key<'a>, 8>,
) {
    if line.is_empty() {
        return;
    }
    // `end` closes the innermost open subgraph.
    if line == "end" {
        cluster_stack.pop();
        return;
    }
    if let Some(rest) = strip_keyword(line, "subgraph") {
        let (id, title) = parse_subgraph_header(rest);
        let parent = cluster_stack.last().copied();
        if let Some(p) = &parent {
            if let Some(sg) = graph.subgraphs.iter_mut().find(|s| &s.id == p) {
                if !sg.members.contains(&id) {
                    sg.members.push(id);
                }
            }
        }
        if graph.cluster(id).is_none() {
            graph.subgraphs.push(Cluster {
                id,
                title,
                members: InlineVec::default(),
                parent,
            });
        }
        cluster_stack.push(id);
        return;
    }
    if let Some(rest) = strip_keyword(line, "classDef") {
        parse_class_def(rest, graph);
        return;
    }
    if let Some(rest) = strip_keyword(line, "class") {
        parse_class_apply(rest, graph);
        return;
    }
    if let Some(rest) = strip_keyword(line, "style") {
        parse_style_directive(rest, graph);
        return;
    }
    if let Some(rest) = strip_keyword(line, "click") {
        parse_click(rest, graph);
        return;
    }
    parse_edges_or_node(line, graph, cluster_stack.last());
}

/// Strips a leading bare keyword (`subgraph`, `class`, …) and the whitespace
/// after it, returning the remainder; `None` if the line is not that keyword
/// as a whole word.
fn strip_keyword<'a>(line: &'a str, kw: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(kw)?;
    if rest.is_empty() {
        return Some(rest);
    }
    rest.starts_with(|c: char| c.is_whitespace())
        .then(|| rest.trim_start())
}

/// Parses a `subgraph` header into `(id, title)`. `subgraph id [Title]` gives
/// an explicit id; `subgraph "A title"` or `subgraph A title` uses the text
/// as both id and title (id de-spaced).
fn parse_subgraph_header(rest: &str) -> (Key<'_>, &str) {
    let rest = rest.trim();
    if rest.is_empty() {
        return ("sg".into(), "");
    }
    // `id [Title]` / `id (Title)` / `id {Title}` — explicit id then a shaped
    // title.
    if let Some(open) = rest.find(['[', '(', '{']) {
        let id = rest[..open].trim();
        if !id.is_empty() && id.chars().all(is_id_char) {
            if let Some((title, _)) = parse_shape(&rest[open..]) {
                return (id.into(), title);
            }
        }
    }
    let text = unquote(rest);
    let normalize = text.contains(char::is_whitespace);
    (Key { text, normalize }, text)
}

/// Parses `classDef name fill:#rgb,stroke:#rgb,color:#rgb,...` into a
/// [`ClassDef`] (first definition of a name wins; later ones are ignored).
fn parse_class_def<'a>(rest: &'a str, graph: &mut Flow<'a>) {
    let rest = rest.trim().trim_end_matches(';');
    let mut it = rest.splitn(2, char::is_whitespace);
    let Some(name) = it.next().map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let style = parse_style_props(it.next().unwrap_or(""));
    if graph.class_def(name).is_none() {
        graph.class_defs.push((name, style));
    }
}

/// Parses `class A,B,C name`: attaches the class `name` to each listed node
/// (declaring a bare node if it is referenced here first).
fn parse_class_apply<'a>(rest: &'a str, graph: &mut Flow<'a>) {
    let rest = rest.trim().trim_end_matches(';');
    let Some(sp) = rest.rfind(char::is_whitespace) else {
        return;
    };
    let (ids, name) = (rest[..sp].trim(), rest[sp..].trim());
    if name.is_empty() {
        return;
    }
    for id in ids.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(real) = upsert_node(graph, id) {
            if let Some(i) = graph.index_of(real) {
                graph.nodes[i].class = Some(name);
            }
        }
    }
}

/// Parses `style A fill:#rgb,stroke:#rgb,...`: a per-node style override
/// layered over the node's class (resolved in [`apply_classes`]).
fn parse_style_directive<'a>(rest: &'a str, graph: &mut Flow<'a>) {
    let rest = rest.trim().trim_end_matches(';');
    let mut it = rest.splitn(2, char::is_whitespace);
    let Some(id) = it.next().map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let style = parse_style_props(it.next().unwrap_or(""));
    if let Some(real) = upsert_node(graph, id) {
        if let Some(i) = graph.index_of(real) {
            // The per-node `style` patches over whatever the class set.
            graph.nodes[i].style = graph.nodes[i].style.patch(style);
        }
    }
}

/// Parses a `fill:#rgb,stroke:#rgb,color:#rgb,stroke-width:2px` property list
/// into a [`NodeStyle`] (unknown keys ignored, every color via [`css_color`]).
fn parse_style_props(props: &str) -> NodeStyle {
    let mut s = NodeStyle::default();
    for prop in props.split([',', ';']) {
        let Some((k, v)) = prop.split_once(':') else {
            continue;
        };
        let key = k.trim();
        if key.eq_ignore_ascii_case("fill") {
            s.fill = css_color(v);
        } else if key.eq_ignore_ascii_case("stroke") {
            s.stroke = css_color(v);
        } else if key.eq_ignore_ascii_case("color") {
            s.text = css_color(v);
        }
    }
    s
}

/// Resolves every node's [`NodeStyle`]: its attached `class`'s `classDef`,
/// then any per-node `style` already patched on top. Called once after the
/// whole source is parsed so a `classDef` may appear after the `class`.
fn apply_classes(graph: &mut Flow<'_>) {
    for i in 0..graph.nodes.len() {
        if let Some(name) = graph.nodes[i].class {
            if let Some(cd) = graph.class_def(name) {
                // Class first, then the per-node `style` already stored wins.
                graph.nodes[i].style = cd.patch(graph.nodes[i].style);
            }
        }
    }
}

/// Parses `click NODE "url" "tooltip"` or `click NODE href "url"` into a
/// `(node id, href)` entry (the tooltip, if any, is dropped — the terminal
/// has no hover). The node is declared if referenced here first.
fn parse_click<'a>(rest: &'a str, graph: &mut Flow<'a>) {
    let rest = rest.trim();
    let mut it = rest.splitn(2, char::is_whitespace);
    let Some(id) = it.next().map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let mut tail = it.next().unwrap_or("").trim();
    // Optional `href` / `call` keyword before the quoted url.
    if let Some(after) = tail.strip_prefix("href") {
        tail = after.trim_start();
    }
    let href = first_quoted(tail).or_else(|| {
        // Bare (unquoted) url up to the next whitespace.
        tail.split_whitespace().next()
    });
    let Some(href) = href.filter(|h| !h.is_empty()) else {
        return;
    };
    if let Some(real) = upsert_node(graph, id) {
        graph.clicks.push((real, href));
    }
}

/// The contents of the first `"..."` span in `s`, if any.
fn first_quoted(s: &str) -> Option<&str> {
    let start = s.find('"')? + 1;
    let end = s[start..].find('"')? + start;
    Some(&s[start..end])
}

/// Parses an edge-chain or lone-node statement, declaring any new node into
/// `cluster` (the innermost open `subgraph`) when given.
///
/// An endpoint may be a `&`-joined group (`A & B`), so each operator connects
/// every node on its left to every node on its right (a Cartesian fan); a
/// chained line `A --> B --> C` is split operator by operator, the right group
/// of one edge becoming the left group of the next, so the middle node is
/// declared exactly once and both links are recorded.
fn parse_edges_or_node<'a>(line: &'a str, graph: &mut Flow<'a>, cluster: Option<&Key<'a>>) {
    let mut rest = line;
    let mut left_ids: Option<InlineVec<&str, 8>> = None;
    let mut produced_edge = false;
    while let Some((left, edge, tail)) = split_edge(rest) {
        let from_ids = match left_ids.take() {
            Some(ids) => ids,
            None => group_ids(graph, left, cluster),
        };
        let (right, next_rest) = match split_edge(tail) {
            Some((r, _, _)) => (&tail[..r.len()], Some(tail)),
            None => (tail, None),
        };
        let to_ids = group_ids(graph, right, cluster);
        for &from in &from_ids {
            for &to in &to_ids {
                graph.edges.push(Arc {
                    from,
                    to,
                    label: edge.label,
                    kind: edge.kind,
                });
                produced_edge = true;
            }
        }
        match next_rest {
            Some(after) => {
                left_ids = Some(to_ids);
                rest = after;
            }
            None => break,
        }
    }
    if !produced_edge {
        if let Some(id) = upsert_node(graph, line) {
            register_member(graph, id, cluster);
        }
    }
}

/// Records `id` as a direct member of cluster `cluster` (if any and not
/// already listed).
fn register_member<'a>(graph: &mut Flow<'a>, id: &'a str, cluster: Option<&Key<'a>>) {
    if let Some(c) = cluster {
        if let Some(sg) = graph.subgraphs.iter_mut().find(|s| &s.id == c) {
            if !sg.members.contains(&id.into()) {
                sg.members.push(id.into());
            }
        }
    }
}

/// Resolves a `&`-joined endpoint group (`A & B[x] & C`) into its node ids,
/// declaring each on first use and registering it into `cluster`.
fn group_ids<'a>(
    graph: &mut Flow<'a>,
    group: &'a str,
    cluster: Option<&Key<'a>>,
) -> InlineVec<&'a str, 8> {
    split_top_level(group, '&')
        .filter_map(|tok| {
            let id = upsert_node(graph, tok.trim())?;
            register_member(graph, id, cluster);
            Some(id)
        })
        .collect()
}

/// Splits `s` at every `sep` that sits at bracket depth 0 and outside a
/// double-quoted span, so a separator buried in a node label is preserved.
fn split_top_level(s: &str, sep: char) -> impl Iterator<Item = &str> {
    let mut depth = 0i32;
    let mut quoted = false;
    s.split(move |c| {
        match c {
            '"' => quoted = !quoted,
            _ if quoted => {}
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => depth = (depth - 1).max(0),
            _ => return c == sep && depth == 0,
        }
        false
    })
}

/// An edge token's resolved style and label, between its two endpoints.
struct EdgeToken<'a> {
    kind: EdgeKind,
    label: Option<&'a str>,
}

/// Splits a statement at its *first* edge operator into
/// `(left_node, edge, right_node)`, or `None` if the line has no edge.
///
/// Recognises `-->`, `---`, `-.->`, `==>`, the inline-label forms
/// `-->|text|` / `-- text -->`, and their thick/dotted variants. The scan
/// skips over bracketed (`[]` `()` `{}`) and double-quoted node-label spans so
/// an arrow-like sequence *inside* a label (`A["x-->y"]`) is never mistaken
/// for an operator. [`parse_edges_or_node`] re-applies this on the tail to
/// walk a chained `A --> B --> C` link by link.
fn split_edge(line: &str) -> Option<(&str, EdgeToken<'_>, &str)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut depth = 0i32;
    let mut in_quote = false;
    while i < bytes.len() {
        let c = bytes[i] as char;
        if in_quote {
            if c == '"' {
                in_quote = false;
            }
            i += 1;
            continue;
        }
        match c {
            '"' => {
                in_quote = true;
                i += 1;
                continue;
            }
            '[' | '(' | '{' => {
                depth += 1;
                i += 1;
                continue;
            }
            ']' | ')' | '}' => {
                depth = (depth - 1).max(0);
                i += 1;
                continue;
            }
            _ => {}
        }
        if depth == 0 && (c == '-' || c == '=') && i > 0 {
            if let Some((op_end, kind, label)) = scan_operator(line, i) {
                let left = &line[..i];
                let right = &line[op_end..];
                if !left.trim().is_empty() && !right.trim().is_empty() {
                    return Some((left, EdgeToken { kind, label }, right));
                }
            }
        }
        i += 1;
    }
    None
}

/// Tries to read a full edge operator starting at byte `start` in `line`,
/// returning `(byte_after_operator, kind, label)`.
fn scan_operator(line: &str, start: usize) -> Option<(usize, EdgeKind, Option<&str>)> {
    let rest = &line[start..];
    let lead = rest.chars().next()?;

    if rest.starts_with("-.") {
        if let Some(after) = rest.strip_prefix("-.->") {
            let (after, label) = take_pipe_label(after);
            return Some((line.len() - after.len(), EdgeKind::Dotted, label));
        }
        if let Some(body) = rest.strip_prefix("-.") {
            if let Some(end) = body.find(".->") {
                let label = clean_label(&body[..end]);
                let after = &body[end + 3..];
                return Some((line.len() - after.len(), EdgeKind::Dotted, label));
            }
        }
        return None;
    }

    if lead == '=' {
        let run = rest.chars().take_while(|&c| c == '=').count();
        if run >= 2 {
            let body = &rest[run..];
            if let Some(after) = body.strip_prefix('>') {
                let (after, label) = take_pipe_label(after);
                return Some((line.len() - after.len(), EdgeKind::Thick, label));
            }
            if let Some(close) = body.find("==>") {
                let label = clean_label(&body[..close]);
                let after = &body[close + 3..];
                return Some((line.len() - after.len(), EdgeKind::Thick, label));
            }
            if let Some(close) = body.find("==") {
                let label = clean_label(&body[..close]);
                let after = &body[close + 2..];
                return Some((line.len() - after.len(), EdgeKind::Thick, label));
            }
        }
        return None;
    }

    if lead == '-' {
        let run = rest.chars().take_while(|&c| c == '-').count();
        if run >= 2 {
            let body = &rest[run..];
            if let Some(after) = body.strip_prefix('>') {
                let (after, label) = take_pipe_label(after);
                return Some((line.len() - after.len(), EdgeKind::Arrow, label));
            }
            if let Some(close) = body.find("-->") {
                let label = clean_label(&body[..close]);
                let after = &body[close + 3..];
                return Some((line.len() - after.len(), EdgeKind::Arrow, label));
            }
            if let Some(close) = body.find("---") {
                let label = clean_label(&body[..close]);
                let after = &body[close + 3..];
                return Some((line.len() - after.len(), EdgeKind::Open, label));
            }
            if run >= 3 || body.trim_start().starts_with(|c: char| c != '-') {
                return Some((start + run, EdgeKind::Open, None));
            }
        }
    }
    None
}

/// Consumes a `|label|` immediately following an arrow, returning the
/// remaining text and the cleaned label (if present).
fn take_pipe_label(after: &str) -> (&str, Option<&str>) {
    let trimmed = after.trim_start();
    if let Some(body) = trimmed.strip_prefix('|') {
        if let Some(end) = body.find('|') {
            let label = clean_label(&body[..end]);
            return (&body[end + 1..], label);
        }
    }
    (after, None)
}

/// Trims and unquotes an edge label; an empty result is `None`.
fn clean_label(raw: &str) -> Option<&str> {
    let t = raw.trim();
    let t = t
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(t);
    let t = t.trim();
    if t.is_empty() { None } else { Some(t) }
}

/// Parses a node token (`A`, `A[label]`, `A(round)`, `A{dec}`, `A((c))`, and
/// the `A:::class` skin shorthand), inserts it if new (first declaration wins
/// for shape/label), records a `:::` class, and returns its id. A blank token
/// yields `None`.
fn upsert_node<'a>(graph: &mut Flow<'a>, token: &'a str) -> Option<&'a str> {
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    // `A:::name` / `A[x]:::name` — split the class off before shape parsing
    // (the `:::` is outside any bracket span).
    let (body, class) = split_class_shorthand(token);
    let (id, label, shape) = parse_node(body)?;
    match graph.index_of(id) {
        Some(idx) => {
            if graph.nodes[idx].shape == Shape::Rectangle
                && graph.nodes[idx].label == graph.nodes[idx].id
                && (shape != Shape::Rectangle || label != id)
            {
                graph.nodes[idx].label = label;
                graph.nodes[idx].shape = shape;
            }
            if let Some(c) = class {
                graph.nodes[idx].class = Some(c);
            }
        }
        None => graph.nodes.push(Vertex {
            id,
            label,
            shape,
            class,
            style: NodeStyle::default(),
        }),
    }
    Some(id)
}

/// Splits a trailing `:::class` skin shorthand off a node token, returning
/// `(token_without_class, class_name)`. A `:::` inside a bracket/quote span is
/// left alone (it is label text, not a class).
fn split_class_shorthand(token: &str) -> (&str, Option<&str>) {
    let mut depth = 0i32;
    let mut in_quote = false;
    let bytes = token.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        let c = bytes[i] as char;
        if in_quote {
            if c == '"' {
                in_quote = false;
            }
            i += 1;
            continue;
        }
        match c {
            '"' => in_quote = true,
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => depth = (depth - 1).max(0),
            ':' if depth == 0 && &bytes[i..i + 3] == b":::" => {
                let name = token[i + 3..].trim();
                if !name.is_empty() {
                    return (token[..i].trim_end(), Some(name));
                }
            }
            _ => {}
        }
        i += 1;
    }
    (token, None)
}

/// Splits a node token into `(id, label, shape)`. The id is the leading run
/// before any bracket; the bracket style picks the shape; a missing bracket
/// reuses the id as the label.
fn parse_node(token: &str) -> Option<(&str, &str, Shape)> {
    let token = token.trim();
    let open = token.find(['[', '(', '{']);
    let (id, rest) = match open {
        Some(i) => (token[..i].trim(), &token[i..]),
        None => (token, ""),
    };
    if id.is_empty() || !id.chars().all(is_id_char) {
        return None;
    }
    if rest.is_empty() {
        return Some((id, id, Shape::Rectangle));
    }
    let (label, shape) = parse_shape(rest)?;
    Some((id, label, shape))
}

/// Parses the bracketed `rest` of a node token (`[..]`, `(..)`, `{..}`,
/// `((..))`) into its `(label, shape)`.
fn parse_shape(rest: &str) -> Option<(&str, Shape)> {
    let (shape, open_len, close): (Shape, usize, &str) = if rest.starts_with("((") {
        (Shape::Circle, 2, "))")
    } else if let Some(stripped) = rest.strip_prefix('[') {
        let _ = stripped;
        (Shape::Rectangle, 1, "]")
    } else if rest.starts_with('(') {
        (Shape::Round, 1, ")")
    } else if rest.starts_with('{') {
        (Shape::Diamond, 1, "}")
    } else {
        return None;
    };
    let body = &rest[open_len..];
    let end = body.rfind(close)?;
    let inner = &body[..end];
    Some((unquote(inner.trim()), shape))
}

/// Strips a single pair of surrounding double quotes, if present.
fn unquote(s: &str) -> &str {
    s.strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .unwrap_or(s)
}

/// Whether `c` may appear in a node id (alphanumerics plus `_`/`-`/`.`, the
/// practical subset Mermaid ids use).
fn is_id_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.')
}
