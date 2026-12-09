//! The pages and the nodes of a damaged page tree that do not name their parent, as each should
//! (ISO 32000-1, 7.7.3.2): what they inherit comes from the node that names them.

use std::collections::{HashMap, HashSet};

use hayro_syntax::Pdf;
use hayro_syntax::object::{
    Array, Dict, MaybeRef, Name, ObjRef, Object as HayroObject, ObjectIdentifier,
};

use super::Document;

/// The node above each page and each node that names none it has, by where that one is written.
#[derive(Debug, Clone, Default)]
pub(crate) struct Strays(HashMap<usize, ObjectIdentifier>);

impl Strays {
    pub(crate) fn of(pdf: &Pdf) -> Self {
        let mut strays = Self::default();
        let catalog = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id());
        if let Some(root) = catalog.and_then(|catalog| catalog.get_ref(b"Pages"))
            && !all_lead_to(pdf, root.into())
        {
            strays.find(pdf, root.into());
        }
        strays
    }

    /// The node above `node`.
    pub(crate) fn parent_of<'a>(&self, node: &Dict<'a>) -> Option<MaybeRef<Dict<'a>>> {
        match self.above(node) {
            Some(above) => Some(MaybeRef::Ref(ObjRef::from(above))),
            None => node.get_raw::<Dict<'a>>(b"Parent"),
        }
    }

    /// The node above `node`, when that does not name it.
    pub(crate) fn above(&self, node: &Dict<'_>) -> Option<ObjectIdentifier> {
        self.0.get(&place(node)).copied()
    }

    /// Go down the tree from `root` as hayro does.
    fn find(&mut self, pdf: &Pdf, root: ObjectIdentifier) {
        let mut visited = HashSet::from([root]);
        let mut are_nodes = HashMap::new();
        let mut around = vec![(kids(pdf.xref().get::<Dict<'_>>(root)), root)];
        while let Some((kids, above)) = around.last_mut() {
            let above = *above;
            let Some(kid) = kids.next() else {
                around.pop();
                continue;
            };
            let (node, id) = match kid {
                MaybeRef::Ref(id) if !visited.insert(id.into()) => continue,
                MaybeRef::Ref(id) => (pdf.xref().get::<Dict<'_>>(id.into()), id.into()),
                // What is in it has no nearer object to inherit from.
                MaybeRef::NotRef(node) => (node.into_dict(), above),
            };
            let Some(node) = node else {
                continue;
            };
            let names_one = match node.get_raw::<Dict<'_>>(b"Parent") {
                Some(MaybeRef::Ref(parent)) => *are_nodes
                    .entry(ObjectIdentifier::from(parent))
                    .or_insert_with(|| pdf.xref().get::<Dict<'_>>(parent.into()).is_some()),
                Some(MaybeRef::NotRef(_)) => true,
                None => false,
            };
            if !names_one {
                self.0.insert(place(&node), above);
            }
            if node.get::<Name<'_>>(b"Type").as_deref() == Some(b"Pages") {
                around.push((self::kids(Some(node)), id));
            }
        }
    }
}

impl Document {
    /// The node of the page tree above `node`, whether that names it or not.
    #[doc(hidden)]
    pub fn node_above<'a>(&self, node: &Dict<'a>) -> Option<MaybeRef<Dict<'a>>> {
        self.strays.parent_of(node)
    }
}

/// Whether going up from each page leads to `root`, or around.
fn all_lead_to(pdf: &Pdf, root: ObjectIdentifier) -> bool {
    let mut known = HashSet::from([root]);
    pdf.pages().iter().all(|page| {
        let mut parent = page.raw().get_raw::<Dict<'_>>(b"Parent");
        loop {
            parent = match parent {
                Some(MaybeRef::Ref(id)) if !known.insert(id.into()) => return true,
                Some(MaybeRef::Ref(id)) => match pdf.xref().get::<Dict<'_>>(id.into()) {
                    Some(node) => node.get_raw::<Dict<'_>>(b"Parent"),
                    None => return false,
                },
                Some(MaybeRef::NotRef(_)) => return true,
                None => return false,
            };
        }
    })
}

fn kids<'a>(node: Option<Dict<'a>>) -> Box<dyn Iterator<Item = MaybeRef<HayroObject<'a>>> + 'a> {
    match node.and_then(|node| node.get::<Array<'a>>(b"Kids")) {
        Some(kids) => Box::new(kids.raw_iter()),
        None => Box::new(std::iter::empty()),
    }
}

fn place(node: &Dict<'_>) -> usize {
    node.data().as_ptr().addr()
}
