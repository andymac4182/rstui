use super::scan::Value;
use super::{Canvas, CanvasColor, CanvasEdge, CanvasNode, Endpoint, NodeKind, Side};
use crate::inline_vec::InlineVec;

#[derive(Clone, Copy)]
pub(super) enum Kind<'a> {
    Group {
        label: Option<&'a str>,
    },
    Text(&'a str),
    File {
        file: &'a str,
        subpath: Option<&'a str>,
    },
    Link(&'a str),
}

impl Default for Kind<'_> {
    fn default() -> Self {
        Self::Text("")
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Node<'a> {
    pub id: &'a str,
    pub kind: Kind<'a>,
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
    pub color: Option<CanvasColor>,
}

#[derive(Clone, Copy)]
pub(super) struct Edge<'a> {
    pub id: &'a str,
    pub from_node: &'a str,
    pub from_side: Option<Side>,
    pub from_end: Endpoint,
    pub to_node: &'a str,
    pub to_side: Option<Side>,
    pub to_end: Endpoint,
    pub color: Option<CanvasColor>,
    pub label: Option<&'a str>,
}
impl Default for Edge<'_> {
    fn default() -> Self {
        Self {
            id: "",
            from_node: "",
            from_side: None,
            from_end: Endpoint::None,
            to_node: "",
            to_side: None,
            to_end: Endpoint::Arrow,
            color: None,
            label: None,
        }
    }
}

impl Node<'_> {
    pub(super) fn owned(self) -> CanvasNode {
        CanvasNode {
            id: self.id.to_owned(),
            kind: match self.kind {
                Kind::Text(t) => NodeKind::Text(t.to_owned()),
                Kind::File { file, subpath } => NodeKind::File {
                    file: file.to_owned(),
                    subpath: subpath.map(str::to_owned),
                },
                Kind::Link(s) => NodeKind::Link(s.to_owned()),
                Kind::Group { label } => NodeKind::Group {
                    label: label.map(str::to_owned),
                },
            },
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
            color: self.color,
        }
    }
}
impl Edge<'_> {
    pub(super) fn owned(self) -> CanvasEdge {
        CanvasEdge {
            id: self.id.to_owned(),
            from_node: self.from_node.to_owned(),
            from_side: self.from_side,
            from_end: self.from_end,
            to_node: self.to_node.to_owned(),
            to_side: self.to_side,
            to_end: self.to_end,
            color: self.color,
            label: self.label.map(str::to_owned),
        }
    }
}

pub(super) trait Model {
    fn nodes(&self) -> impl ExactSizeIterator<Item = Node<'_>>;
    fn edges(&self) -> impl Iterator<Item = Edge<'_>>;
    fn find(&self, id: &str) -> Option<Node<'_>> {
        self.nodes().find(|n| n.id == id)
    }
}

impl Model for Canvas {
    fn nodes(&self) -> impl ExactSizeIterator<Item = Node<'_>> {
        self.nodes.iter().map(|n| Node {
            id: &n.id,
            kind: match &n.kind {
                NodeKind::Text(t) => Kind::Text(t),
                NodeKind::File { file, subpath } => Kind::File {
                    file,
                    subpath: subpath.as_deref(),
                },
                NodeKind::Link(s) => Kind::Link(s),
                NodeKind::Group { label } => Kind::Group {
                    label: label.as_deref(),
                },
            },
            x: n.x,
            y: n.y,
            width: n.width,
            height: n.height,
            color: n.color,
        })
    }
    fn edges(&self) -> impl Iterator<Item = Edge<'_>> {
        self.edges.iter().map(|e| Edge {
            id: &e.id,
            from_node: &e.from_node,
            from_side: e.from_side,
            from_end: e.from_end,
            to_node: &e.to_node,
            to_side: e.to_side,
            to_end: e.to_end,
            color: e.color,
            label: e.label.as_deref(),
        })
    }
}

#[derive(Default)]
pub(super) struct Borrowed<'a> {
    nodes: InlineVec<Node<'a>, 32>,
    edges: InlineVec<Edge<'a>, 32>,
}

impl<'a> From<Value<'a>> for Borrowed<'a> {
    fn from(root: Value<'a>) -> Self {
        Self {
            nodes: root.nodes().collect(),
            edges: root.edges().collect(),
        }
    }
}
impl Model for Borrowed<'_> {
    fn nodes(&self) -> impl ExactSizeIterator<Item = Node<'_>> {
        self.nodes.iter().copied()
    }
    fn edges(&self) -> impl Iterator<Item = Edge<'_>> {
        self.edges.iter().copied()
    }
}
