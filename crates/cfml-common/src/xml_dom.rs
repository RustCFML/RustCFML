//! The child-node order of the XML DOM that `xmlParse` builds, and a registry
//! of live XML documents.
//!
//! An XML node is a CFML struct. Its element children are in `xmlChildren` and
//! its direct character data, concatenated, in `xmlText` — the two views CFML
//! code reads and writes. Neither says where the text sat between the elements,
//! nor keeps comments or processing instructions, which XPath and `toString()`
//! both need. `xmlParse` therefore also records every child node, in document
//! order, in `xmlNodes`, as Lucee does: text runs, CDATA sections, comments,
//! processing instructions, and the element structs themselves (the same
//! handles as in `xmlChildren`).
//!
//! `xmlNodes` is a record taken at parse time, while CFML code edits
//! `xmlChildren` and `xmlText`. [`ordered_children`] reconciles the three, so a
//! document edited after parsing still reads in a sensible order; see there.
//!
//! An XML struct does not know its parent either. Lucee's nodes do, so an
//! XPath search that starts from an element can look above it. To answer the
//! same questions, every document is put in a registry of weak handles when it
//! is created, and [`owner_document`] finds the live document that contains a
//! given element struct.

use crate::dynamic::{CfmlStruct, CfmlValue, StructInner};
use parking_lot::RwLock as PlRwLock;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, Weak};

/// The kind of a non-element child node, from its `xmlType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeafKind {
    Text,
    CData,
    Comment,
    ProcessingInstruction,
}

/// One child of an element or document, in document order.
#[derive(Clone)]
pub enum XmlChild {
    /// An element, from `xmlChildren` (or the document's `xmlRoot`).
    Element(CfmlStruct),
    /// A text, CDATA, comment or processing-instruction node from `xmlNodes`,
    /// read once: its `xmlValue`, and for a processing instruction its target.
    Leaf {
        node: CfmlStruct,
        kind: LeafKind,
        value: Arc<crate::cfmstr::CfmStr>,
        target: Option<Arc<crate::cfmstr::CfmStr>>,
    },
    /// The element's `xmlText`, when it no longer matches the text nodes
    /// recorded in `xmlNodes` (CFML code assigned it) or there is no record.
    Text(Arc<crate::cfmstr::CfmStr>),
}

/// The `xmlType` values `xmlParse` gives the non-element nodes.
pub const TEXT: &str = "TEXT";
pub const CDATA_SECTION: &str = "CDATA_SECTION";
pub const COMMENT: &str = "COMMENT";
pub const PROCESSING_INSTRUCTION: &str = "PROCESSING_INSTRUCTION";

fn string_arc(v: &CfmlValue) -> Arc<crate::cfmstr::CfmStr> {
    match v {
        CfmlValue::String(s) => s.clone(),
        other => Arc::new(other.as_string().into()),
    }
}

/// Read a recorded node under one lock: `None` for an element (or anything
/// that is not a leaf node).
fn read_leaf(node: &CfmlStruct) -> Option<(LeafKind, Arc<crate::cfmstr::CfmStr>, Option<Arc<crate::cfmstr::CfmStr>>)> {
    node.with_read(|m| {
        let kind = match m.get("xmlType") {
            Some(CfmlValue::String(t)) => {
                let t = t.as_str();
                if t.eq_ignore_ascii_case(TEXT) {
                    LeafKind::Text
                } else if t.eq_ignore_ascii_case(CDATA_SECTION) {
                    LeafKind::CData
                } else if t.eq_ignore_ascii_case(COMMENT) {
                    LeafKind::Comment
                } else if t.eq_ignore_ascii_case(PROCESSING_INSTRUCTION) {
                    LeafKind::ProcessingInstruction
                } else {
                    return None;
                }
            }
            _ => return None,
        };
        let value = m
            .get("xmlValue")
            .or_else(|| m.get("xmlText"))
            .map(string_arc)
            .unwrap_or_default();
        let target = (kind == LeafKind::ProcessingInstruction)
            .then(|| m.get("xmlName").map(string_arc).unwrap_or_default());
        Some((kind, value, target))
    })
}

fn structs_of(v: Option<&CfmlValue>) -> Vec<CfmlStruct> {
    match v {
        Some(CfmlValue::Array(a)) => a.with_read(|items| {
            items
                .iter()
                .filter_map(|c| match c {
                    CfmlValue::Struct(s) => Some(s.clone()),
                    _ => None,
                })
                .collect()
        }),
        _ => Vec::new(),
    }
}

/// The children of an element, or of a document, in document order.
///
/// `xmlChildren` is authoritative for the elements, `xmlText` for the
/// character data, and `xmlNodes` supplies everything else and the positions:
///
/// * A comment or processing instruction keeps its place after the element it
///   followed when parsed. If that element has since been removed it moves up
///   behind the nearest earlier element that is still there; elements added
///   since carry no such nodes with them.
/// * While the recorded text and CDATA nodes still concatenate to `xmlText`
///   they keep their places too. Once `xmlText` has been assigned, Lucee's
///   setter has removed the text, CDATA and comment nodes and appended the new
///   text as one node after the last child; this reads the same.
pub fn ordered_children(node: &CfmlStruct) -> Vec<XmlChild> {
    let (elements, text, recorded) = node.with_read(|m| {
        let is_document = m.get("xmlRoot").is_some() || m.get("__xmlDoc").is_some();
        let elements = if is_document {
            match m.get("xmlRoot") {
                Some(CfmlValue::Struct(root)) => vec![root.clone()],
                _ => Vec::new(),
            }
        } else {
            structs_of(m.get("xmlChildren"))
        };
        let text = if is_document {
            Arc::new(Default::default())
        } else {
            m.get("xmlText").map(string_arc).unwrap_or_default()
        };
        (elements, text, structs_of(m.get("xmlNodes")))
    });

    if recorded.is_empty() {
        let mut out = Vec::with_capacity(elements.len() + 1);
        if !text.is_empty() {
            out.push(XmlChild::Text(text));
        }
        out.extend(elements.into_iter().map(XmlChild::Element));
        return out;
    }

    // Classify the record. The usual case, a document nobody has edited, has
    // its elements in `xmlChildren` order, so match them positionally and only
    // fall back to a lookup table when that fails.
    enum Rec {
        Element(usize),
        Gone,
        Leaf(XmlChild, LeafKind),
    }
    let mut by_position: Option<HashMap<usize, usize>> = None;
    let mut next = 0usize;
    let mut classified = Vec::with_capacity(recorded.len());
    for n in recorded {
        if by_position.is_none() && elements.get(next).is_some_and(|e| e.ptr_eq(&n)) {
            classified.push(Rec::Element(next));
            next += 1;
            continue;
        }
        match read_leaf(&n) {
            Some((kind, value, target)) => classified.push(Rec::Leaf(
                XmlChild::Leaf {
                    node: n,
                    kind,
                    value,
                    target,
                },
                kind,
            )),
            None => {
                let table = by_position.get_or_insert_with(|| {
                    elements
                        .iter()
                        .enumerate()
                        .rev()
                        .map(|(i, e)| (e.backing_ptr(), i))
                        .collect()
                });
                classified.push(match table.get(&n.backing_ptr()) {
                    Some(&i) => Rec::Element(i),
                    None => Rec::Gone,
                });
            }
        }
    }

    // Do the recorded text and CDATA nodes still spell `xmlText`?
    let mut rest = text.as_str();
    let mut keep_text = true;
    for rec in &classified {
        if let Rec::Leaf(XmlChild::Leaf { value, .. }, LeafKind::Text | LeafKind::CData) = rec {
            match rest.strip_prefix(value.as_str()) {
                Some(r) => rest = r,
                None => {
                    keep_text = false;
                    break;
                }
            }
        }
    }
    keep_text &= rest.is_empty();

    // Non-element nodes grouped by the surviving element they follow
    // (`leading` = before the first one).
    let mut leading: Vec<XmlChild> = Vec::new();
    let mut after: Vec<Vec<XmlChild>> = vec![Vec::new(); elements.len()];
    let mut anchor: Option<usize> = None;
    for rec in classified {
        match rec {
            Rec::Element(i) => anchor = Some(i),
            Rec::Gone => {}
            Rec::Leaf(child, kind) => {
                if !keep_text && kind != LeafKind::ProcessingInstruction {
                    // What assigning `xmlText` removed.
                    continue;
                }
                match anchor {
                    Some(i) => after[i].push(child),
                    None => leading.push(child),
                }
            }
        }
    }

    let mut out = leading;
    for (element, nodes) in elements.into_iter().zip(after) {
        out.push(XmlChild::Element(element));
        out.extend(nodes);
    }
    if !keep_text && !text.is_empty() {
        out.push(XmlChild::Text(text));
    }
    out
}

/// What [`ordered_children`] read from a node, by identity: the struct's
/// mutation version and the handles in its child arrays. A cached reading of
/// the node is still good while [`ChildSnapshot::matches`] says so.
///
/// Writing to the node's own keys bumps the version; adding, removing or
/// replacing an element of `xmlChildren` or `xmlNodes` in place changes the
/// handle lists; editing an attribute bumps the attributes struct's version. Editing the struct of a text or comment node does not show
/// here: those are read when the parent is.
pub struct ChildSnapshot {
    version: u32,
    children: Vec<usize>,
    nodes: Vec<usize>,
    /// The `xmlAttributes` struct and its version: editing an attribute
    /// writes to that struct, not to the node.
    attrs: (usize, u32),
}

fn attrs_of(v: Option<&CfmlValue>) -> (usize, u32) {
    match v {
        Some(CfmlValue::Struct(a)) => (a.backing_ptr(), a.with_read(|m| m.version())),
        _ => (0, 0),
    }
}

fn ptrs_of(v: Option<&CfmlValue>) -> Vec<usize> {
    match v {
        Some(CfmlValue::Array(a)) => a.with_read(|items| {
            items
                .iter()
                .map(|c| match c {
                    CfmlValue::Struct(s) => s.backing_ptr(),
                    _ => 0,
                })
                .collect()
        }),
        Some(CfmlValue::Struct(s)) => vec![s.backing_ptr()],
        _ => Vec::new(),
    }
}

fn ptrs_match(v: Option<&CfmlValue>, expected: &[usize]) -> bool {
    match v {
        Some(CfmlValue::Array(a)) => a.with_read(|items| {
            items.len() == expected.len()
                && items.iter().zip(expected).all(|(c, &p)| match c {
                    CfmlValue::Struct(s) => s.backing_ptr() == p,
                    _ => p == 0,
                })
        }),
        Some(CfmlValue::Struct(s)) => expected == [s.backing_ptr()],
        _ => expected.is_empty(),
    }
}

impl ChildSnapshot {
    pub fn take(node: &CfmlStruct) -> Self {
        node.with_read(|m| {
            let children_key = if m.get("xmlRoot").is_some() { "xmlRoot" } else { "xmlChildren" };
            ChildSnapshot {
                version: m.version(),
                children: ptrs_of(m.get(children_key)),
                nodes: ptrs_of(m.get("xmlNodes")),
                attrs: attrs_of(m.get("xmlAttributes")),
            }
        })
    }

    /// Whether nothing has been written to the node's own keys since: its
    /// name, text and the arrays it holds are as they were. Cheaper than
    /// [`ChildSnapshot::matches`], which also compares the child arrays'
    /// contents and the attributes.
    pub fn same_version(&self, node: &CfmlStruct) -> bool {
        node.with_read(|m| m.version()) == self.version
    }

    pub fn matches(&self, node: &CfmlStruct) -> bool {
        node.with_read(|m| {
            let children_key = if m.get("xmlRoot").is_some() { "xmlRoot" } else { "xmlChildren" };
            m.version() == self.version
                && ptrs_match(m.get(children_key), &self.children)
                && ptrs_match(m.get("xmlNodes"), &self.nodes)
                && attrs_of(m.get("xmlAttributes")) == self.attrs
        })
    }
}

// ---------------------------------------------------------------------------
// Registry of live documents
// ---------------------------------------------------------------------------

struct Registry {
    /// Keyed by the document's backing address; the value carries the order of
    /// registration, so a search tries the newest document first.
    docs: HashMap<usize, (u64, Weak<PlRwLock<StructInner>>)>,
    next_seq: u64,
    /// Size at which dead entries are next pruned.
    prune_at: usize,
}

static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(|| {
    Mutex::new(Registry {
        docs: HashMap::new(),
        next_seq: 0,
        prune_at: 64,
    })
});

fn registry() -> std::sync::MutexGuard<'static, Registry> {
    REGISTRY.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Record a document so [`owner_document`] can find it. Holds no reference:
/// a dropped document drops out. Registering one twice is harmless.
pub fn register_document(doc: &CfmlStruct) {
    let key = doc.backing_ptr();
    let mut reg = registry();
    if let Some((_, weak)) = reg.docs.get(&key) {
        if CfmlStruct::from_weak_backing(weak).is_some_and(|live| live.ptr_eq(doc)) {
            return;
        }
    }
    let seq = reg.next_seq;
    reg.next_seq += 1;
    reg.docs.insert(key, (seq, doc.weak_backing()));
    if reg.docs.len() >= reg.prune_at {
        reg.docs.retain(|_, (_, weak)| weak.strong_count() > 0);
        reg.prune_at = (reg.docs.len() * 2).max(64);
    }
}

/// The live, registered document whose tree contains `element`, if any.
///
/// Walks each document's elements comparing identities, newest document
/// first, so it costs a pass over the documents' elements. XmlSearch only asks
/// when an expression looks outside the element it was given.
pub fn owner_document(element: &CfmlStruct) -> Option<CfmlStruct> {
    owner_document_path(element).map(|(doc, _)| doc)
}

/// Like [`owner_document`], with the elements from the document's root
/// element down to `element` itself.
pub fn owner_document_path(element: &CfmlStruct) -> Option<(CfmlStruct, Vec<CfmlStruct>)> {
    let mut docs: Vec<(u64, CfmlStruct)> = registry()
        .docs
        .values()
        .filter_map(|(seq, weak)| CfmlStruct::from_weak_backing(weak).map(|d| (*seq, d)))
        .collect();
    docs.sort_by_key(|(seq, _)| std::cmp::Reverse(*seq));
    docs.into_iter()
        .find_map(|(_, doc)| path_in_document(&doc, element).map(|path| (doc, path)))
}

/// The elements from `doc`'s root element down to `target`, if it is there.
fn path_in_document(doc: &CfmlStruct, target: &CfmlStruct) -> Option<Vec<CfmlStruct>> {
    // Depth-first, keeping each node's parent so the path can be read back.
    let mut nodes: Vec<(CfmlStruct, Option<usize>)> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    if let Some(CfmlValue::Struct(root)) = doc.get_ci("xmlRoot") {
        nodes.push((root, None));
        stack.push(0);
    }
    while let Some(i) = stack.pop() {
        if nodes[i].0.ptr_eq(target) {
            let mut path = Vec::new();
            let mut cur = Some(i);
            while let Some(c) = cur {
                path.push(nodes[c].0.clone());
                cur = nodes[c].1;
            }
            path.reverse();
            return Some(path);
        }
        let children = nodes[i].0.with_read(|m| m.get("xmlChildren").cloned());
        if let Some(CfmlValue::Array(children)) = children {
            children.with_read(|items| {
                for c in items {
                    if let CfmlValue::Struct(s) = c {
                        nodes.push((s.clone(), Some(i)));
                        stack.push(nodes.len() - 1);
                    }
                }
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dynamic::ValueMap;

    fn node(map: &[(&str, CfmlValue)]) -> CfmlStruct {
        let mut m = ValueMap::default();
        for (k, v) in map {
            m.insert((*k).to_string(), v.clone());
        }
        match CfmlValue::strukt(m) {
            CfmlValue::Struct(s) => s,
            _ => unreachable!(),
        }
    }

    fn leaf(ty: &str, value: &str) -> CfmlStruct {
        node(&[
            ("xmlType", CfmlValue::string(ty.to_string())),
            ("xmlValue", CfmlValue::string(value.to_string())),
        ])
    }

    fn elem(name: &str) -> CfmlStruct {
        node(&[
            ("xmlName", CfmlValue::string(name.to_string())),
            ("xmlType", CfmlValue::string("ELEMENT".to_string())),
            ("xmlText", CfmlValue::string(String::new())),
            ("xmlChildren", CfmlValue::array(Vec::new())),
        ])
    }

    /// `<p>a<!--c-->b<x/>d</p>` as xmlParse records it.
    fn parsed() -> (CfmlStruct, CfmlStruct) {
        let x = elem("x");
        let p = node(&[
            ("xmlName", CfmlValue::string("p".to_string())),
            ("xmlText", CfmlValue::string("abd".to_string())),
            ("xmlChildren", CfmlValue::array(vec![CfmlValue::Struct(x.clone())])),
            (
                "xmlNodes",
                CfmlValue::array(vec![
                    CfmlValue::Struct(leaf(TEXT, "a")),
                    CfmlValue::Struct(leaf(COMMENT, "c")),
                    CfmlValue::Struct(leaf(TEXT, "b")),
                    CfmlValue::Struct(x.clone()),
                    CfmlValue::Struct(leaf(TEXT, "d")),
                ]),
            ),
        ]);
        (p, x)
    }

    fn shape(children: &[XmlChild]) -> String {
        children
            .iter()
            .map(|c| match c {
                XmlChild::Element(e) => e.get_ci("xmlName").unwrap().as_string(),
                XmlChild::Leaf { kind, value, .. } => format!("{:?}:{}", kind, value),
                XmlChild::Text(t) => format!("text:{}", t),
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    #[test]
    fn recorded_order_is_kept() {
        let (p, _) = parsed();
        assert_eq!(
            shape(&ordered_children(&p)),
            "Text:a,Comment:c,Text:b,x,Text:d"
        );
    }

    #[test]
    fn an_appended_element_goes_last_and_a_removed_one_drops_out() {
        let (p, x) = parsed();
        let y = elem("y");
        p.insert(
            "xmlChildren".to_string(),
            CfmlValue::array(vec![CfmlValue::Struct(y), CfmlValue::Struct(x)]),
        );
        // y is new: it carries nothing; x keeps the text that followed it.
        assert_eq!(
            shape(&ordered_children(&p)),
            "Text:a,Comment:c,Text:b,y,x,Text:d"
        );
        p.insert("xmlChildren".to_string(), CfmlValue::array(Vec::new()));
        assert_eq!(shape(&ordered_children(&p)), "Text:a,Comment:c,Text:b,Text:d");
    }

    #[test]
    fn assigning_xml_text_replaces_text_and_comments() {
        let (p, _) = parsed();
        p.insert("xmlText".to_string(), CfmlValue::string("new".to_string()));
        assert_eq!(shape(&ordered_children(&p)), "x,text:new");
    }

    #[test]
    fn without_a_record_text_comes_first() {
        let e = elem("e");
        e.insert("xmlText".to_string(), CfmlValue::string("t".to_string()));
        e.insert(
            "xmlChildren".to_string(),
            CfmlValue::array(vec![CfmlValue::Struct(elem("k"))]),
        );
        assert_eq!(shape(&ordered_children(&e)), "text:t,k");
    }

    #[test]
    fn the_registry_finds_an_element_s_document_and_forgets_a_dropped_one() {
        let (p, x) = parsed();
        let doc = node(&[("xmlRoot", CfmlValue::Struct(p))]);
        register_document(&doc);
        assert!(owner_document(&x).is_some_and(|d| d.ptr_eq(&doc)));
        assert!(owner_document(&elem("stranger")).is_none());
        drop(doc);
        assert!(owner_document(&x).is_none());
    }
}
