//! A document checked against its limits: the deadline, and what interpreting its pages would
//! cost, without interpreting them.

use std::collections::HashSet;

use crate::document::Document;
use crate::error::{Error, Result};
use crate::limits::{Limits, Peaks, Walker};
use crate::object::ObjId;

impl Document {
    pub fn check_time(&self) -> Result<()> {
        self.limits.check_time()
    }

    /// Check that interpreting the pages of the input (rendering, tagging) stays within
    /// [`Document::limits`], without interpreting them: every content stream drawing them reads
    /// is walked once, and what drawing each page costs is added up, each form counted each time
    /// it is drawn. Also bounded: what the interpreter builds from images, mesh shadings and CID
    /// font widths. The interpreter has no bounds of its own.
    ///
    /// Returns the most a page spent on each bound.
    ///
    /// # Errors
    /// [`Error::LimitExceeded`] naming the bound passed, [`Error::Timeout`].
    pub fn check_pages(&self) -> Result<Peaks> {
        self.limits.check_time()?;
        let mut walker = Walker::new(self.limits);
        for page in self.pdf.pages().iter() {
            walker.page(page)?;
            self.limits.check_time()?;
        }
        Ok(walker.peaks)
    }

    /// Check that interpreting page `page_index` (0-based), its annotations' appearances included,
    /// stays within [`Document::limits`], as [`Document::check_pages`] checks every page: for a
    /// caller that draws one page. A page found within them is not walked again; the deadline
    /// is checked every time.
    ///
    /// # Errors
    /// [`Error::LimitExceeded`] naming the bound passed, [`Error::Timeout`],
    /// [`Error::InvalidArgument`] for a page the document does not have.
    pub fn check_page(&self, page_index: usize) -> Result<()> {
        self.limits.check_time()?;
        if self
            .checked
            .lock()
            .is_ok_and(|checked| checked.contains(&page_index))
        {
            return Ok(());
        }
        let pages = self.pdf.pages();
        let page = pages
            .get(page_index)
            .ok_or(Error::InvalidArgument { what: "page index" })?;
        let mut walker = Walker::new(self.limits);
        if let Ok(streams) = self.streams.lock() {
            walker.streams.clone_from(&streams);
        }
        walker.page(page)?;
        if let Ok(mut streams) = self.streams.lock() {
            streams.extend(walker.streams);
        }
        if let Ok(mut checked) = self.checked.lock() {
            checked.insert(page_index);
        }
        Ok(())
    }

    /// Check that interpreting `content` with the resources of page `page_index` (0-based) stays
    /// within [`Document::limits`], as [`Document::check_pages`] checks a page's own content: for
    /// a caller that draws content of its own over a page.
    ///
    /// # Errors
    /// [`Error::LimitExceeded`] naming the bound passed, [`Error::Timeout`],
    /// [`Error::InvalidArgument`] for a page the document does not have.
    pub fn check_content(&self, page_index: usize, content: &[u8]) -> Result<()> {
        self.limits.check_time()?;
        let pages = self.pdf.pages();
        let page = pages
            .get(page_index)
            .ok_or(Error::InvalidArgument { what: "page index" })?;
        Walker::new(self.limits).content_of(content, page.resources())?;
        Ok(())
    }

    /// The most interpreting a page of the input would spend on each bound of the limits, measured
    /// as [`Document::check_pages`] does but without bounds, but the deadline and
    /// [`Limits::max_stream_bytes`]: what calibrates them.
    ///
    /// # Errors
    /// [`Error::Timeout`], [`Error::LimitExceeded`] for a stream past its bound.
    pub fn measure_pages(&self) -> Result<Peaks> {
        let mut walker = Walker::new(self.measuring());
        self.limits.check_time()?;
        for page in self.pdf.pages().iter() {
            walker.page(page)?;
            self.limits.check_time()?;
        }
        Ok(walker.peaks)
    }

    /// The limits of a walk that measures: streams stay bounded, it must not decode what the
    /// limits would refuse.
    fn measuring(&self) -> Limits {
        Limits {
            deadline: self.limits.deadline,
            max_stream_bytes: self.limits.max_stream_bytes,
            ..Limits::unbounded()
        }
    }

    /// The forms, images and tiling patterns the pages draw, their annotations' included.
    ///
    /// # Errors
    /// As [`Document::measure_pages`]; as [`Document::reopened_keeping_numbers`] for a modified
    /// document, read again.
    pub(crate) fn drawn_streams(&self) -> Result<HashSet<ObjId>> {
        let reread;
        let reader = if self.is_modified() {
            reread = self.reopened_keeping_numbers()?;
            &reread
        } else {
            self
        };
        let mut walker = Walker::recording(self.measuring());
        for page in reader.pdf.pages().iter() {
            walker.page(page)?;
            self.limits.check_time()?;
        }
        let drawn = walker.into_drawn().into_iter();
        Ok(drawn
            .filter_map(|id| {
                Some(ObjId {
                    number: id.obj_number,
                    generation: u16::try_from(id.gen_number).ok()?,
                })
            })
            .collect())
    }

    /// Exclude time spent in a caller-supplied external service from the document deadline.
    #[doc(hidden)]
    pub fn external_call<T>(&mut self, call: impl FnOnce() -> T) -> T {
        self.limits.external_call(call)
    }
}
