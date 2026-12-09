//! The pages and the nodes of a damaged page tree whose `/Parent` is not the node above them as
//! hayro goes down the tree from its root: none, one outside the tree, an object that is no node,
//! or a node written in the `/Kids` of another, which no `/Parent` can name. hayro hands down what
//! a page inherits as it goes down (ISO 32000-1, 7.7.3.4), and the parent named is not read.

use std::collections::{HashMap, HashSet};

use hayro_syntax::Pdf;
use hayro_syntax::object::{
    Array, Dict, MaybeRef, Name, ObjRef, Object as HayroObject, ObjectIdentifier,
};
use hayro_syntax::xref::XRef;

use super::Document;

/// The node above each page and node that does not name it, by where that one is written.
#[derive(Debug, Clone, Default)]
pub(crate) struct Strays(HashMap<usize, Above>);

/// Where a node of the page tree is.
#[derive(Debug, Clone)]
enum Above {
    /// Above the root: nothing.
    Nothing,
    /// An object of its own.
    Node(ObjectIdentifier),
    /// Written in the `/Kids` of `holder`, then of each kid at `path`.
    Written {
        holder: ObjectIdentifier,
        path: Vec<usize>,
    },
}

impl Above {
    /// The node written as kid `index` of this one.
    fn within(&self, index: usize) -> Self {
        match self {
            Self::Nothing => Self::Nothing,
            Self::Node(holder) => Self::Written {
                holder: *holder,
                path: vec![index],
            },
            Self::Written { holder, path } => Self::Written {
                holder: *holder,
                path: path.iter().copied().chain([index]).collect(),
            },
        }
    }

    /// Whether `node` names this one as its parent.
    fn is_named_by(&self, node: &Dict<'_>) -> bool {
        match (self, node.get_raw::<Dict<'_>>(b"Parent")) {
            (Self::Nothing, parent) => parent.is_none(),
            (Self::Node(id), Some(MaybeRef::Ref(parent))) => ObjectIdentifier::from(parent) == *id,
            _ => false,
        }
    }
}

impl Strays {
    pub(crate) fn of(pdf: &Pdf) -> Self {
        let mut strays = Self::default();
        let catalog = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id());
        if let Some(root) = catalog.and_then(|catalog| catalog.get_ref(b"Pages")) {
            strays.find(pdf.xref(), root.into());
        }
        strays
    }

    /// The node above `node`.
    pub(crate) fn parent_of<'a>(
        &self,
        node: &Dict<'a>,
        xref: &'a XRef,
    ) -> Option<MaybeRef<Dict<'a>>> {
        match self.0.get(&place(node)) {
            Some(Above::Nothing) => None,
            Some(Above::Node(id)) => Some(MaybeRef::Ref(ObjRef::from(*id))),
            Some(Above::Written { holder, path }) => {
                written(xref, *holder, path).map(MaybeRef::NotRef)
            }
            None => node.get_raw::<Dict<'a>>(b"Parent"),
        }
    }

    /// The object of the node above `node`, when that does not name it: the node, or the one it
    /// is written in, where what it has is written too.
    pub(crate) fn above(&self, node: &Dict<'_>) -> Option<ObjectIdentifier> {
        match self.0.get(&place(node)) {
            Some(Above::Node(id) | Above::Written { holder: id, .. }) => Some(*id),
            Some(Above::Nothing) | None => None,
        }
    }

    /// Go down the tree from `root` as hayro does.
    fn find(&mut self, xref: &XRef, root: ObjectIdentifier) {
        let root_node = xref.get::<Dict<'_>>(root);
        if let Some(node) = &root_node
            && !Above::Nothing.is_named_by(node)
        {
            self.0.insert(place(node), Above::Nothing);
        }
        let mut visited = HashSet::from([root]);
        let mut around = vec![(kids(root_node), Above::Node(root), 0)];
        while let Some((kids, above, next)) = around.last_mut() {
            let Some(kid) = kids.next() else {
                around.pop();
                continue;
            };
            let index = *next;
            *next += 1;
            let (node, itself) = match kid {
                MaybeRef::Ref(id) if !visited.insert(id.into()) => continue,
                MaybeRef::Ref(id) => (xref.get::<Dict<'_>>(id.into()), Above::Node(id.into())),
                MaybeRef::NotRef(node) => (node.into_dict(), above.within(index)),
            };
            let Some(node) = node else {
                continue;
            };
            if !above.is_named_by(&node) {
                self.0.insert(place(&node), above.clone());
            }
            if node.get::<Name<'_>>(b"Type").as_deref() == Some(b"Pages") {
                around.push((self::kids(Some(node)), itself, 0));
            }
        }
    }
}

/// The node written in the `/Kids` of `holder`, then of each kid at `path`.
fn written<'a>(xref: &'a XRef, holder: ObjectIdentifier, path: &[usize]) -> Option<Dict<'a>> {
    let mut node = xref.get::<Dict<'a>>(holder)?;
    for index in path {
        let kid = node.get::<Array<'a>>(b"Kids")?.raw_iter().nth(*index)?;
        node = match kid {
            MaybeRef::NotRef(kid) => kid.into_dict()?,
            MaybeRef::Ref(_) => return None,
        };
    }
    Some(node)
}

impl Document {
    /// The node of the page tree above `node`, whether that names it or not.
    #[doc(hidden)]
    pub fn node_above<'a>(&'a self, node: &Dict<'a>) -> Option<MaybeRef<Dict<'a>>> {
        self.strays.parent_of(node, self.pdf.xref())
    }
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
