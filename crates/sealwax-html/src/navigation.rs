//! Metadata, bookmarks and links use page coordinates, independent of drawing transforms.

use sealwax_compose::{Composition, Info, Link, LinkTarget, OutlineEntry};
use sealwax_core::{Error, Limits, Result};
use umbruch::display_list::PrintPages;
use umbruch::layout::components::{GoToDestination, Hyperlink};

use crate::{Report, points};

pub(super) fn add(
    source: &PrintPages,
    dest: &mut Composition,
    report: &mut Report,
    limits: &Limits,
) -> Result<()> {
    let tree = &source.structure;
    let meta = &tree.metadata;
    dest.info = Info {
        title: tree.title.clone(),
        language: tree.lang.clone(),
        author: (!meta.authors.is_empty()).then(|| meta.authors.join(", ")),
        subject: meta.description.clone(),
        keywords: meta.keywords.clone(),
        ..Default::default()
    };
    for entry in &source.outline {
        limits.check_time()?;
        let Some(top) = top(source, &entry.destination) else {
            report.count("bookmark without a page");
            continue;
        };
        dest.outline.push(OutlineEntry {
            title: entry.title.clone(),
            level: u32::from(entry.level),
            page: entry.destination.page,
            top: Some(top),
        });
    }
    for link in &source.hyperlinks {
        limits.check_time()?;
        let Some(page) = dest.pages.get_mut(link.page) else {
            report.count("link without a page");
            continue;
        };
        let Some(target) = target(source, link) else {
            report.count("unsupported link");
            continue;
        };
        if page.links.len() as u64 >= limits.max_annotations {
            return Err(Error::LimitExceeded {
                what: "max_annotations",
            });
        }
        let rect = link.rect;
        let x = points(rect.x);
        let y = page.height - points(rect.y);
        let label = link.node.and_then(|i| tree.nodes.get(i as usize));
        page.links.push(Link {
            rect: [x, y - points(rect.height), x + points(rect.width), y],
            target,
            description: label.and_then(|n| n.link_text.clone()).unwrap_or_default(),
        });
    }
    Ok(())
}

fn top(doc: &PrintPages, dest: &GoToDestination) -> Option<f64> {
    Some(points(doc.pages.get(dest.page)?.height) - points(dest.y))
}

fn target(doc: &PrintPages, link: &Hyperlink) -> Option<LinkTarget> {
    if let Some(dest) = &link.destination {
        return Some(LinkTarget::Page {
            index: dest.page,
            top: top(doc, dest)?,
        });
    }
    let href = link.href.trim();
    let (scheme, _) = href.split_once(':')?;
    let safe = ["http", "https", "mailto", "tel"]
        .iter()
        .any(|s| scheme.eq_ignore_ascii_case(s));
    (safe && !href.chars().any(char::is_control)).then(|| LinkTarget::Uri(href.to_owned()))
}
