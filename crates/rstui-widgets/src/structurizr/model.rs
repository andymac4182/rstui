//! A render borrows labels from either the token storage or a caller's
//! workspace. Only generated IDs and keys may need their own bytes.
use super::{Autolayout, Element, ElementKind, Relationship, View, ViewKind, Workspace};
use crate::inline_vec::InlineVec;
use rstui_core::InlineText;

pub(super) struct Item<'a> {
    pub id: InlineText<32>,
    pub kind: ElementKind,
    pub name: &'a str,
    pub description: Option<&'a str>,
    pub technology: Option<&'a str>,
    pub tags: InlineVec<&'a str, 4>,
    pub parent: Option<usize>,
}

impl Default for Item<'_> {
    fn default() -> Self {
        Self {
            id: Default::default(),
            kind: ElementKind::Person,
            name: Default::default(),
            description: None,
            technology: None,
            tags: InlineVec::default(),
            parent: Default::default(),
        }
    }
}
impl<'a> From<&'a Element> for Item<'a> {
    fn from(item: &'a Element) -> Self {
        Self {
            id: InlineText::from(item.id.as_str()),
            kind: item.kind,
            name: item.name.as_str(),
            description: item.description.as_deref(),
            technology: item.technology.as_deref(),
            tags: item.tags.iter().map(String::as_str).collect(),
            parent: item.parent,
        }
    }
}
impl From<&Item<'_>> for Element {
    fn from(item: &Item<'_>) -> Self {
        Self {
            id: item.id.as_str().to_owned(),
            kind: item.kind,
            name: item.name.to_owned(),
            description: item.description.map(str::to_owned),
            technology: item.technology.map(str::to_owned),
            tags: item.tags.iter().map(|s| (*s).to_owned()).collect(),
            parent: item.parent,
        }
    }
}

pub(super) struct Panel<'a> {
    pub kind: ViewKind,
    pub scope: Option<usize>,
    pub key: InlineText<32>,
    pub title: Option<&'a str>,
    pub description: Option<&'a str>,
    pub include: InlineVec<&'a str, 8>,
    pub exclude: InlineVec<&'a str, 8>,
    pub autolayout: Autolayout,
    pub environment: Option<&'a str>,
    pub is_default: bool,
}

impl Default for Panel<'_> {
    fn default() -> Self {
        Self {
            kind: ViewKind::Other,
            scope: Default::default(),
            key: Default::default(),
            title: None,
            description: None,
            include: InlineVec::default(),
            exclude: InlineVec::default(),
            autolayout: Default::default(),
            environment: None,
            is_default: Default::default(),
        }
    }
}
impl<'a> From<&'a View> for Panel<'a> {
    fn from(item: &'a View) -> Self {
        Self {
            kind: item.kind,
            scope: item.scope,
            key: InlineText::from(item.key.as_str()),
            title: item.title.as_deref(),
            description: item.description.as_deref(),
            include: item.include.iter().map(String::as_str).collect(),
            exclude: item.exclude.iter().map(String::as_str).collect(),
            autolayout: item.autolayout,
            environment: item.environment.as_deref(),
            is_default: item.is_default,
        }
    }
}
impl From<&Panel<'_>> for View {
    fn from(item: &Panel<'_>) -> Self {
        Self {
            kind: item.kind,
            scope: item.scope,
            key: item.key.as_str().to_owned(),
            title: item.title.map(str::to_owned),
            description: item.description.map(str::to_owned),
            include: item.include.iter().map(|s| (*s).to_owned()).collect(),
            exclude: item.exclude.iter().map(|s| (*s).to_owned()).collect(),
            autolayout: item.autolayout,
            environment: item.environment.map(str::to_owned),
            is_default: item.is_default,
        }
    }
}

#[derive(Default)]
pub(super) struct Edge<'a> {
    pub source: usize,
    pub destination: usize,
    pub description: Option<&'a str>,
    pub technology: Option<&'a str>,
}

impl<'a> From<&'a Relationship> for Edge<'a> {
    fn from(item: &'a Relationship) -> Self {
        Self {
            source: item.source,
            destination: item.destination,
            description: item.description.as_deref(),
            technology: item.technology.as_deref(),
        }
    }
}
impl From<&Edge<'_>> for Relationship {
    fn from(item: &Edge<'_>) -> Self {
        Self {
            source: item.source,
            destination: item.destination,
            description: item.description.map(str::to_owned),
            technology: item.technology.map(str::to_owned),
        }
    }
}

#[derive(Default)]
pub(super) struct Model<'a> {
    pub name: Option<&'a str>,
    pub description: Option<&'a str>,
    pub elements: InlineVec<Item<'a>, 32>,
    pub relationships: InlineVec<Edge<'a>, 48>,
    pub views: InlineVec<Panel<'a>, 8>,
}

impl<'a> From<&'a Workspace> for Model<'a> {
    fn from(item: &'a Workspace) -> Self {
        Self {
            name: item.name.as_deref(),
            description: item.description.as_deref(),
            elements: item.elements.iter().map(Item::from).collect(),
            relationships: item.relationships.iter().map(Edge::from).collect(),
            views: item.views.iter().map(Panel::from).collect(),
        }
    }
}
impl From<&Model<'_>> for Workspace {
    fn from(item: &Model<'_>) -> Self {
        Self {
            name: item.name.map(str::to_owned),
            description: item.description.map(str::to_owned),
            elements: item.elements.iter().map(Element::from).collect(),
            relationships: item.relationships.iter().map(Relationship::from).collect(),
            views: item.views.iter().map(View::from).collect(),
        }
    }
}

impl Model<'_> {
    /// The index of the element whose id matches `id` (case-sensitive, the
    /// DSL's rule), falling back to a unique case-insensitive name match so a
    /// `source -> "Some Name"` style reference still resolves.
    pub(super) fn resolve(&self, id: &str) -> Option<usize> {
        if let Some(i) = self.elements.iter().position(|e| e.id.as_str() == id) {
            return Some(i);
        }
        let mut hit = None;
        for (i, e) in self.elements.iter().enumerate() {
            if e.name.eq_ignore_ascii_case(id) {
                if hit.is_some() {
                    return None;
                }
                hit = Some(i);
            }
        }
        hit
    }

    /// Direct children of element `idx`, in declaration order.
    pub(super) fn children(&self, idx: usize) -> impl Iterator<Item = usize> + '_ {
        self.elements
            .iter()
            .enumerate()
            .filter(move |(_, e)| e.parent == Some(idx))
            .map(|(i, _)| i)
    }
}
impl Item<'_> {
    /// Whether the element carries the conventional `External` tag.
    pub(super) fn is_external(&self) -> bool {
        self.tags.iter().any(|t| t.eq_ignore_ascii_case("external"))
    }
}
