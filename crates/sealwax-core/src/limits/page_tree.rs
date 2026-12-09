//! What hayro reads of the page tree as it opens a document: for each page, its dictionary, its
//! boxes and its resources, however many pages share them.

use std::collections::{HashMap, HashSet};

use hayro_syntax::Pdf;
use hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier};

use super::named::written;
use super::work::as_u64;
use super::{Limits, exceeded};
use crate::error::Result;

/// The most the page tree may take: the bytes read, and a thousand for each page, which hayro
/// keeps. The resources of the pages count apart, and those of a large file may take more: its
/// pages may all share some that name the images of each.
const MAX_READ: u64 = 1 << 29;
/// What the resources may take besides, for each byte of the file: the 10,000 pages of a document
/// FPDF writes, each with its image, take about 700.
const READ_PER_BYTE: u64 = 1 << 10;
const PER_PAGE: u64 = 1 << 10;
/// The bytes read between two looks at the clock.
const CLOCK_EVERY: u64 = 1 << 20;
/// What each node may have or inherit besides resources.
const INHERITED: [&[u8]; 3] = [b"MediaBox", b"CropBox", b"Rotate"];
/// What resources hold.
const RESOURCES: [&[u8]; 7] = [
    b"ExtGState",
    b"Font",
    b"ColorSpace",
    b"XObject",
    b"Pattern",
    b"Shading",
    b"Properties",
];

/// Check what the page tree of `pdf` takes, whichever of `catalogs` hayro starts from.
pub(super) fn check(pdf: &Pdf, catalogs: &[ObjectIdentifier], limits: &Limits) -> Result<()> {
    let bytes = as_u64(pdf.data().as_ref().len());
    let more = bytes.saturating_mul(READ_PER_BYTE);
    check_within(pdf, catalogs, limits, MAX_READ, more)
}

fn check_within(
    pdf: &Pdf,
    catalogs: &[ObjectIdentifier],
    limits: &Limits,
    most: u64,
    more: u64,
) -> Result<()> {
    let mut trees = HashSet::new();
    for catalog in catalogs {
        let catalog = pdf.xref().get::<Dict<'_>>(*catalog);
        let Some(pages) = catalog.and_then(|it| it.get_ref(b"Pages")) else {
            continue;
        };
        if !trees.insert(ObjectIdentifier::from(pages)) {
            continue;
        }
        let mut tree = Tree {
            pdf,
            limits,
            most,
            more,
            read: 0,
            resources_read: 0,
            next_look: CLOCK_EVERY,
            resources: HashMap::new(),
            numbered: HashMap::new(),
        };
        let root = pdf.xref().get::<Dict<'_>>(pages.into());
        match root.filter(|root| root.get::<Array<'_>>(b"Kids").is_some()) {
            Some(root) => tree.nodes(root)?,
            None => tree.all_objects()?,
        }
    }
    Ok(())
}

struct Tree<'a> {
    pdf: &'a Pdf,
    limits: &'a Limits,
    most: u64,
    /// What the resources may take past `most`.
    more: u64,
    read: u64,
    resources_read: u64,
    next_look: u64,
    /// What reading each dictionary of resources takes, by where it is.
    resources: HashMap<usize, u64>,
    /// The resources of their own object, and their size: hayro reads them again for each page
    /// that names them, and this walk need not.
    numbered: HashMap<ObjectIdentifier, (Option<Dict<'a>>, u64)>,
}

impl<'a> Tree<'a> {
    fn read(&mut self, bytes: u64) -> Result<()> {
        self.read = self.read.saturating_add(bytes);
        self.look()
    }

    fn read_resources(&mut self, bytes: u64) -> Result<()> {
        self.resources_read = self.resources_read.saturating_add(bytes);
        self.look()
    }

    fn look(&mut self) -> Result<()> {
        if self.read > self.most || self.resources_read > self.most.saturating_add(self.more) {
            return Err(exceeded("page tree"));
        }
        let read = self.read.saturating_add(self.resources_read);
        if read >= self.next_look {
            self.next_look = read.saturating_add(CLOCK_EVERY);
            self.limits.check_time()?;
        }
        Ok(())
    }

    /// Follow the tree as hayro does: an object once, what is written in a node each time.
    fn nodes(&mut self, root: Dict<'a>) -> Result<()> {
        let mut visited: HashSet<ObjectIdentifier> = root.obj_id().into_iter().collect();
        let mut around = vec![(kids(&root), self.node(&root, None)?)];
        while let Some((kids, resources)) = around.last_mut() {
            let resources = resources.clone();
            let Some(kid) = kids.next() else {
                around.pop();
                continue;
            };
            self.read(8)?;
            let node = match kid {
                MaybeRef::Ref(id) if !visited.insert(id.into()) => continue,
                MaybeRef::Ref(id) => self.pdf.xref().get::<Dict<'a>>(id.into()),
                MaybeRef::NotRef(node) => node.into_dict(),
            };
            let Some(node) = node else {
                continue;
            };
            let own = self.node(&node, resources)?;
            if node.get::<Name<'_>>(b"Type").as_deref() != Some(b"Pages") {
                self.page(own)?;
            } else if node.get::<Array<'_>>(b"Kids").is_some() {
                around.push((self::kids(&node), own));
            }
        }
        Ok(())
    }

    /// Without a tree, hayro takes for a page each object with a content.
    fn all_objects(&mut self) -> Result<()> {
        for object in self.pdf.objects() {
            self.read(size(&object))?;
            if let Object::Dict(page) = object
                && page.contains_key(b"Contents")
            {
                let own = self.node(&page, None)?;
                self.page(own)?;
            }
        }
        Ok(())
    }

    /// Count what hayro reads of `node`, and give its resources, or those it inherits.
    fn node(&mut self, node: &Dict<'a>, inherited: Option<Dict<'a>>) -> Result<Option<Dict<'a>>> {
        self.read(as_u64(node.data().len()))?;
        for key in INHERITED {
            let value = node.get::<Object<'a>>(key);
            self.read(value.as_ref().map_or(0, size))?;
        }
        let (resources, bytes) = match node.get_raw::<Object<'a>>(b"Resources") {
            Some(MaybeRef::Ref(id)) => {
                let xref = self.pdf.xref();
                let numbered = self.numbered.entry(id.into()).or_insert_with(|| {
                    let resources = xref.get::<Object<'a>>(id.into());
                    let bytes = resources.as_ref().map_or(0, size);
                    (resources.and_then(Object::into_dict), bytes)
                });
                numbered.clone()
            }
            Some(MaybeRef::NotRef(resources)) => {
                let bytes = size(&resources);
                (resources.into_dict(), bytes)
            }
            None => (None, 0),
        };
        self.read_resources(bytes)?;
        Ok(resources.or(inherited))
    }

    /// Count what a page with `resources` takes past its dictionary.
    fn page(&mut self, resources: Option<Dict<'a>>) -> Result<()> {
        self.read(PER_PAGE)?;
        let Some(resources) = resources else {
            return Ok(());
        };
        let place = resources.data().as_ptr().addr();
        let bytes = match self.resources.get(&place) {
            Some(bytes) => *bytes,
            None => {
                let entries = RESOURCES.iter();
                let entries = entries.filter_map(|key| resources.get::<Object<'a>>(*key));
                let bytes = entries.map(|entry| size(&entry)).sum();
                self.resources.insert(place, bytes);
                bytes
            }
        };
        self.read_resources(bytes)
    }
}

fn kids<'a>(node: &Dict<'a>) -> Box<dyn Iterator<Item = MaybeRef<Object<'a>>> + 'a> {
    match node.get::<Array<'a>>(b"Kids") {
        Some(kids) => Box::new(kids.raw_iter()),
        None => Box::new(std::iter::empty()),
    }
}

/// The bytes `object` is written with.
fn size(object: &Object<'_>) -> u64 {
    as_u64(match object {
        Object::String(text) => text.as_bytes().len(),
        _ => written(object).map_or(0, <[u8]>::len),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use crate::error::Error;

    fn is_refused(tree: &str, objects: &[String]) -> bool {
        is_refused_with(tree, objects, 0)
    }

    /// Whether the tree `tree` of a document, object 3 and on being `objects`, takes more than 4 MB,
    /// and its resources than that and `more`.
    fn is_refused_with(tree: &str, objects: &[String], more: u64) -> bool {
        let mut data = format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
             2 0 obj << /Type /Pages {tree} >> endobj\n"
        );
        for (number, object) in (3..).zip(objects) {
            data += &format!("{number} 0 obj {object} endobj\n");
        }
        data += "trailer << /Root 1 0 R >>\n";
        let pdf = Pdf::new(data.into_bytes()).unwrap();
        let catalogs = [ObjectIdentifier::new(1, 0)];
        match check_within(&pdf, &catalogs, &Limits::default(), 4 << 20, more) {
            Ok(()) => false,
            Err(Error::LimitExceeded { what: "page tree" }) => true,
            Err(other) => panic!("{other:?}"),
        }
    }

    #[test]
    fn what_each_page_reads_again_counts_each_time() {
        let names = format!("<< {} >>", "/A 1 ".repeat(10_000));
        let sides = format!("[0 0 9 9 {}]", "1 ".repeat(25_000));
        let own = "<< /Contents 9 0 R /Resources << /Font 3 0 R >> >>".to_owned();
        for (tree, page, long) in [
            ("/Resources << /Font 3 0 R >>", "<<>>", &names),
            ("/Resources 3 0 R", "<< /Resources 3 0 R >>", &names),
            ("", "<< /MediaBox 3 0 R >>", &sides),
            ("", "<< /Type /Pages /CropBox 3 0 R /Kids [<<>>] >>", &sides),
        ] {
            let tree = |pages| format!("{tree} /Kids [{}]", page.repeat(pages));
            assert!(is_refused(&tree(100), std::slice::from_ref(long)), "{page}");
            assert!(!is_refused(&tree(50), std::slice::from_ref(long)), "{page}");
        }
        // Without a tree, hayro takes for a page each object with a content.
        let mut objects = vec![names];
        objects.resize(51, own.clone());
        assert!(!is_refused("", &objects));
        objects.resize(101, own);
        assert!(is_refused("", &objects));
    }

    /// The pages of a large document may all share resources that name the images of each.
    #[test]
    fn only_the_resources_of_a_large_file_may_take_more() {
        let names = [format!("<< {} >>", "/A 1 ".repeat(10_000))];
        let tree = |pages| {
            format!(
                "/Resources << /XObject 3 0 R >> /Kids [{}]",
                "<<>>".repeat(pages)
            )
        };
        assert!(is_refused_with(&tree(100), &names, 0));
        assert!(!is_refused_with(&tree(100), &names, 1 << 20));
        assert!(!is_refused_with(&tree(4_000), &[], 1 << 20));
        assert!(is_refused_with(&tree(4_200), &[], 1 << 20));
    }

    /// A document as FPDF writes it: its pages all share resources that name an image for each,
    /// and hayro reads them again for each page. One of 10,000 pages opens in 6 seconds.
    #[test]
    fn many_pages_sharing_resources_that_name_an_image_each_open() {
        const PAGES: u32 = 10_000;
        let names: String = (0..PAGES)
            .map(|page| format!("/I{page} {} 0 R\n", 7 + 3 * page))
            .collect();
        let mut objects = vec![
            (1, "<< /Type /Catalog /Pages 3 0 R >>".to_owned()),
            (2, "<< /Type /Catalog /Pages 4 0 R >>".to_owned()),
            (3, "<< /Type /Pages /Kids [] /Count 0 >>".to_owned()),
            (
                5,
                format!("<< /Font << /F1 6 0 R >> /XObject << {names} >> >>"),
            ),
            (
                6,
                "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
            ),
        ];
        let mut kids = String::new();
        for page in 0..PAGES {
            let first = 7 + 3 * page;
            kids += &format!("{} 0 R ", first + 1);
            let image = "<< /Type /XObject /Subtype /Image /Width 4 /Height 4 /ColorSpace \
                         /DeviceGray /BitsPerComponent 8 /Length 16 >>\nstream\n";
            objects.push((first, format!("{image}{}\nendstream", "\0".repeat(16))));
            objects.push((
                first + 1,
                format!(
                    "<< /Type /Page /Parent 4 0 R /Resources 5 0 R /Contents {} 0 R >>",
                    first + 2
                ),
            ));
            let content = format!(
                "BT /F1 12 Tf 50 50 Td (Page {page}) Tj ET q 100 0 0 100 50 100 cm /I{page} Do Q"
            );
            objects.push((
                first + 2,
                format!(
                    "<< /Length {} >>\nstream\n{content}\nendstream",
                    content.len()
                ),
            ));
        }
        objects.push((
            4,
            format!("<< /Type /Pages /Kids [{kids}] /Count {PAGES} /MediaBox [0 0 595 842] >>"),
        ));
        let mut data = "%PDF-1.7\n".to_owned();
        for (number, object) in objects {
            data += &format!("{number} 0 obj\n{object}\nendobj\n");
        }
        data += "trailer << /Root 1 0 R >>\n";
        // hayro opens it without its pages, as the check does.
        let pdf = Pdf::new(data.into_bytes()).unwrap();
        let catalogs = [ObjectIdentifier::new(2, 0)];
        check(&pdf, &catalogs, &Limits::default()).unwrap();
    }

    /// hayro follows a reference once.
    #[test]
    fn a_page_named_again_is_not_read_again() {
        let tree = format!("/Kids [{}]", "3 0 R ".repeat(100_000));
        assert!(!is_refused(&tree, &["<< /Type /Page >>".to_owned()]));
    }
}
