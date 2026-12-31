//! The in-memory book. Every format is converted into this one compact model:
//! a single UTF-16 text buffer plus flat arrays describing blocks and inline runs.
//! UTF-16 is used because it is what DirectWrite, the clipboard and speech all take.

use crate::hash::Map;

pub const BOLD: u16 = 1;
pub const ITALIC: u16 = 2;
pub const UNDER: u16 = 4;
pub const STRIKE: u16 = 8;
pub const MONO: u16 = 16;
pub const SMALLCAPS: u16 = 32;
pub const SUP: u16 = 64;
pub const SUB: u16 = 128;
/// The span covers one U+FFFC and `link` is an image index.
pub const IMAGE: u16 = 256;

pub const NONE: u32 = u32::MAX;
/// Scale unit: 64 means "same size as body text".
pub const SCALE_ONE: u8 = 64;
pub const INDENT_UNSET: i8 = i8::MIN;
pub const OBJ: u16 = 0xFFFC;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    #[default]
    Para,
    Heading(u8),
    Pre,
    Image,
    Rule,
    Row,
    /// A full page image: comics and PDF.
    Page,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Align {
    /// Follow the reader's own alignment setting.
    #[default]
    Auto,
    Left,
    Center,
    Right,
}

/// Start on a new page.
pub const F_BREAK: u8 = 1;
pub const F_RTL: u8 = 2;
pub const F_QUOTE: u8 = 4;
/// First paragraph after a heading or scene break.
pub const F_FIRST: u8 = 8;

#[derive(Clone, Copy, Debug)]
pub struct Block {
    pub start: u32,
    pub end: u32,
    /// First span. Spans run until the next block's `span0`.
    pub span0: u32,
    /// Image index, row index, or list marker index, depending on `kind`.
    pub data: u32,
    pub kind: Kind,
    pub align: Align,
    /// Left inset in quarter ems.
    pub level: u8,
    /// First line indent requested by the book, in eighths of an em.
    pub indent: i8,
    /// Space above requested by the book, in quarter ems.
    pub gap: u8,
    pub scale: u8,
    pub flags: u8,
}

impl Default for Block {
    fn default() -> Self {
        Block { start: 0, end: 0, span0: 0, data: NONE, kind: Kind::Para, align: Align::Auto, level: 0, indent: INDENT_UNSET, gap: 0, scale: SCALE_ONE, flags: 0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub start: u32,
    pub end: u32,
    pub link: u32,
    pub flags: u16,
    pub scale: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inline {
    pub flags: u16,
    pub scale: u8,
    pub link: u32,
}

impl Default for Inline {
    fn default() -> Self {
        Inline { flags: 0, scale: SCALE_ONE, link: NONE }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub table: u32,
    pub cell0: u32,
    pub cells: u16,
}

#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub start: u32,
    pub end: u32,
    pub col: u16,
    pub span: u16,
    pub header: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Pos(u32),
    Url(Box<str>),
    Dead,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Toc {
    pub title: String,
    pub depth: u8,
    pub pos: u32,
}

/// Supplies the bytes behind images, on demand and from any thread.
pub trait Resources: Send + Sync {
    fn image(&self, index: u32) -> Option<Vec<u8>>;
    /// Formats whose pages are drawn by the system PDF renderer return the document here.
    fn pdf(&self) -> Option<&crate::formats::pdf::Pdf> {
        None
    }
}

pub struct NoResources;
impl Resources for NoResources {
    fn image(&self, _: u32) -> Option<Vec<u8>> {
        None
    }
}

pub struct Doc {
    pub title: String,
    pub author: String,
    /// Lower case language tag such as "en-us", or empty.
    pub lang: String,
    pub format: &'static str,
    pub text: Vec<u16>,
    pub blocks: Vec<Block>,
    pub spans: Vec<Span>,
    pub links: Vec<Link>,
    pub toc: Vec<Toc>,
    pub markers: Vec<Box<str>>,
    pub rows: Vec<Row>,
    pub cells: Vec<Cell>,
    /// Relative column widths per table.
    pub tables: Vec<Box<[u16]>>,
    pub images: u32,
    pub cover: Option<u32>,
    /// The book itself indents paragraphs rather than spacing them.
    pub indented: bool,
    /// Written with thousands of different characters: Chinese, Japanese or Korean.
    pub dense: bool,
    pub res: Box<dyn Resources>,
}

impl Doc {
    pub fn len(&self) -> u32 {
        self.text.len() as u32
    }
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }
    /// True for comics and PDF, where every block is one fixed page.
    pub fn is_paged(&self) -> bool {
        matches!(self.blocks.first(), Some(b) if b.kind == Kind::Page)
    }
    pub fn block_at(&self, pos: u32) -> usize {
        self.blocks.partition_point(|b| b.start <= pos).saturating_sub(1)
    }
    pub fn spans_of(&self, i: usize) -> &[Span] {
        let a = self.blocks[i].span0 as usize;
        let b = self.blocks.get(i + 1).map_or(self.spans.len(), |n| n.span0 as usize);
        &self.spans[a..b]
    }
    pub fn slice(&self, a: u32, b: u32) -> &[u16] {
        let n = self.text.len();
        &self.text[(a as usize).min(n)..(b as usize).min(n)]
    }
    pub fn string(&self, a: u32, b: u32) -> String {
        String::from_utf16_lossy(self.slice(a, b)).replace('\u{FFFC}', "")
    }
    /// Index of the contents entry that covers `pos`.
    pub fn toc_at(&self, pos: u32) -> Option<usize> {
        // Entries are almost always in reading order, but some books list plates out of
        // order, so take the closest one at or before the position.
        let mut best: Option<usize> = None;
        for (i, t) in self.toc.iter().enumerate() {
            if t.pos <= pos && best.is_none_or(|b| t.pos >= self.toc[b].pos) {
                best = Some(i);
            }
        }
        best
    }
}

/// Collects one chapter (or one whole simple document).
#[derive(Default)]
pub struct Builder {
    pub text: Vec<u16>,
    pub blocks: Vec<Block>,
    pub spans: Vec<Span>,
    pub links: Vec<String>,
    pub anchors: Vec<(String, u32)>,
    pub images: Vec<String>,
    pub markers: Vec<Box<str>>,
    pub rows: Vec<Row>,
    pub cells: Vec<Cell>,
    pub tables: Vec<Box<[u16]>>,
    pub title: String,
    cur: Block,
    open: bool,
    space: bool,
    newline: bool,
    in_cell: bool,
    /// Where the current table starts in `rows`, `blocks` and `spans`.
    table_row0: usize,
    table_block0: usize,
    table_span0: usize,
    next_col: u16,
    pending_gap: u8,
    pending_flags: u8,
}

impl Builder {
    /// Position the next character will get. Used for anchors.
    pub fn pos(&self) -> u32 {
        self.text.len() as u32
    }

    pub fn anchor(&mut self, key: String) {
        self.anchors.push((key, self.pos()));
    }

    /// Request a page break before whatever comes next.
    pub fn page_break(&mut self) {
        self.end();
        self.pending_flags |= F_BREAK;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn in_table(&self) -> bool {
        self.in_cell
    }

    /// Set the shape of the next block. Ends the current one.
    pub fn begin(&mut self, proto: Block) {
        self.end();
        if !self.in_cell {
            self.cur = proto;
        }
    }

    fn start_if_needed(&mut self) {
        if self.open {
            return;
        }
        self.open = true;
        self.space = false;
        self.cur.start = self.pos();
        self.cur.span0 = self.spans.len() as u32;
        self.cur.gap = self.cur.gap.max(self.pending_gap);
        self.cur.flags |= self.pending_flags;
        self.pending_gap = 0;
        self.pending_flags = 0;
    }

    fn before_text(&mut self) {
        self.start_if_needed();
        if self.newline {
            self.newline = false;
            self.space = false;
            self.text.push(10);
        }
    }

    fn style(&mut self, from: u32, st: Inline) {
        let to = self.pos();
        if from == to || (st.flags == 0 && st.link == NONE && st.scale == self.cur.scale) {
            return;
        }
        let floor = self.line_start();
        if let Some(l) = self.spans.last_mut()
            && l.start >= floor
            && l.end == from
            && l.flags == st.flags
            && l.link == st.link
            && l.scale == st.scale
            && st.flags & IMAGE == 0
        {
            l.end = to;
            return;
        }
        self.spans.push(Span { start: from, end: to, link: st.link, flags: st.flags, scale: st.scale });
    }

    /// Append text with HTML whitespace collapsing.
    pub fn push(&mut self, s: &str, st: Inline) {
        let b = s.as_bytes();
        let double = memchr::memmem::Finder::new(b"  ");
        let mut i = 0;
        let mut from = NONE;
        while i < b.len() {
            let c = b[i];
            if matches!(c, b' ' | b'\n' | b'\t' | b'\r' | 12) {
                self.space = true;
                i += 1;
                continue;
            }
            if self.space || !self.open || self.newline {
                let sp = self.space;
                self.before_text();
                if sp && self.pos() > self.line_start() && self.text.last() != Some(&10) {
                    self.text.push(32);
                }
                self.space = false;
            }
            if from == NONE {
                from = self.pos();
            }
            // Copy as far as possible in one go. A lone space between words needs no
            // attention, so a stretch usually reaches to the end of the source line.
            let line = memchr::memchr3(b'\n', b'\t', b'\r', &b[i..]).map_or(b.len(), |n| i + n);
            let mut run = double.find(&b[i..line]).map_or(line, |n| i + n);
            while b[run - 1] == b' ' {
                run -= 1;
            }
            append(&mut self.text, &s[i..run]);
            i = run;
        }
        if from != NONE {
            self.style(from, st);
        }
    }

    /// Append text exactly as given.
    pub fn push_raw(&mut self, s: &str, st: Inline) {
        if s.is_empty() {
            return;
        }
        self.before_text();
        let from = self.pos();
        if s.contains('\r') {
            self.text.extend(s.replace("\r\n", "\n").replace('\r', "\n").encode_utf16());
        } else {
            append(&mut self.text, s);
        }
        self.style(from, st);
    }

    pub fn line_break(&mut self) {
        if self.open {
            self.text.push(10);
            self.space = false;
        } else {
            // A break with no text yet reads as vertical space.
            self.pending_gap = self.pending_gap.saturating_add(3).min(12);
        }
    }

    pub fn image(&mut self, key: String, st: Inline) {
        let sp = self.space;
        self.before_text();
        if sp && self.pos() > self.line_start() {
            self.text.push(32);
        }
        self.space = false;
        let from = self.pos();
        self.text.push(OBJ);
        let idx = self.images.len() as u32;
        self.images.push(key);
        self.spans.push(Span { start: from, end: from + 1, link: idx, flags: IMAGE | (st.flags & (SUP | SUB)), scale: st.scale });
    }

    pub fn rule(&mut self) {
        self.end();
        if self.in_cell {
            return;
        }
        self.cur = Block { kind: Kind::Rule, ..Block::default() };
        self.start_if_needed();
        self.text.push(OBJ);
        self.close();
    }

    pub fn page(&mut self, image: u32) {
        self.cur = Block { kind: Kind::Page, data: image, ..Block::default() };
        self.start_if_needed();
        self.text.push(OBJ);
        self.close();
    }

    pub fn add_gap(&mut self, quarter_ems: u8) {
        self.pending_gap = self.pending_gap.max(quarter_ems);
    }

    fn line_start(&self) -> u32 {
        if self.in_cell { self.cells.last().map_or(self.cur.start, |c| c.start) } else { self.cur.start }
    }

    /// Finish the current paragraph.
    pub fn end(&mut self) {
        if self.in_cell {
            if self.pos() > self.line_start() {
                self.newline = true;
            }
            self.space = false;
            return;
        }
        if self.open && self.cur.kind == Kind::Row {
            // Text directly inside a row, outside any cell, ends the row.
            self.row_end();
        } else if self.open {
            self.close();
        }
    }

    fn close(&mut self) {
        self.open = false;
        self.space = false;
        self.newline = false;
        let start = self.cur.start;
        let keep_spaces = self.cur.kind == Kind::Pre;
        // Trim trailing whitespace and forced breaks.
        while self.pos() > start && matches!(self.text.last(), Some(10) | Some(32) | Some(13) | Some(9)) {
            self.text.pop();
        }
        let body = &self.text[start as usize..];
        let blank = body.iter().all(|&c| matches!(c, 0x20 | 0xA0 | 0x3000 | 10 | 0x200B | 0xFEFF));
        if blank && !keep_spaces || body.is_empty() {
            // Books use empty paragraphs as spacing. Turn them into space, not content.
            self.text.truncate(start as usize);
            self.spans.truncate(self.cur.span0 as usize);
            self.pending_gap = self.pending_gap.saturating_add(4).min(12).max(self.cur.gap);
            self.pending_flags |= self.cur.flags & F_BREAK;
            self.cur.flags &= !F_BREAK;
            return;
        }
        let end = self.pos();
        while self.spans.len() as u32 > self.cur.span0 {
            let s = self.spans.last_mut().unwrap();
            if s.start >= end {
                self.spans.pop();
            } else {
                s.end = s.end.min(end);
                break;
            }
        }
        self.cur.end = end;
        let mut b = self.cur;
        // A paragraph holding only pictures becomes picture blocks.
        let imgs = self.spans[b.span0 as usize..].iter().filter(|s| s.flags & IMAGE != 0).count();
        if imgs > 0 && matches!(b.kind, Kind::Para | Kind::Heading(_)) && self.text[start as usize..].iter().all(|&c| matches!(c, OBJ | 32 | 10 | 0xA0)) {
            let spans: Vec<Span> = self.spans.drain(b.span0 as usize..).filter(|s| s.flags & IMAGE != 0).collect();
            self.text.truncate(start as usize);
            for s in spans {
                let at = self.pos();
                self.text.push(OBJ);
                self.blocks.push(Block { start: at, end: at + 1, kind: Kind::Image, data: s.link, span0: self.spans.len() as u32, ..b });
                self.text.push(10);
                b.gap = 0;
                b.flags &= !F_BREAK;
            }
        } else {
            self.blocks.push(b);
            self.text.push(10);
        }
        // Whatever follows without a new `begin` keeps the paragraph shape but not
        // the one-shot properties.
        self.cur.flags &= !(F_BREAK | F_FIRST);
        self.cur.gap = 0;
        if self.cur.kind != Kind::Row && matches!(self.cur.kind, Kind::Para | Kind::Pre) {
            self.cur.data = NONE;
        }
        if matches!(self.cur.kind, Kind::Rule | Kind::Page | Kind::Image) {
            self.cur = Block::default();
        }
    }

    pub fn table_begin(&mut self) {
        self.end();
        // Rows that never had a table around them still form one.
        self.table_end();
    }

    pub fn row_begin(&mut self) {
        self.row_end();
        self.end();
        if self.rows.len() == self.table_row0 {
            (self.table_block0, self.table_span0) = (self.blocks.len(), self.spans.len());
        }
        self.cur = Block { kind: Kind::Row, data: self.rows.len() as u32, ..Block::default() };
        self.start_if_needed();
        self.rows.push(Row { table: self.tables.len() as u32, cell0: self.cells.len() as u32, cells: 0 });
        self.next_col = 0;
    }

    pub fn cell_begin(&mut self, header: bool, span: u16) {
        if self.cur.kind != Kind::Row || !self.open {
            self.row_begin();
        }
        self.cell_end();
        let row = self.rows.last_mut().unwrap();
        if row.cells > 0 {
            self.text.push(9);
        }
        row.cells += 1;
        let at = self.text.len() as u32;
        let span = span.clamp(1, 100);
        self.cells.push(Cell { start: at, end: at, col: self.next_col, span, header });
        self.next_col += span;
        self.in_cell = true;
        self.newline = false;
        self.space = false;
    }

    pub fn cell_end(&mut self) {
        if self.in_cell {
            let start = self.line_start();
            while self.pos() > start && matches!(self.text.last(), Some(10) | Some(32)) {
                self.text.pop();
            }
            let end = self.pos();
            self.cells.last_mut().unwrap().end = end;
            if let Some(s) = self.spans.last_mut() {
                s.end = s.end.min(end.max(s.start));
            }
            self.in_cell = false;
            self.newline = false;
        }
    }

    pub fn row_end(&mut self) {
        self.cell_end();
        if self.open && self.cur.kind == Kind::Row {
            self.open = false;
            let row = *self.rows.last().unwrap();
            let blank = self.cells[row.cell0 as usize..].iter().all(|c| c.start == c.end);
            if blank {
                self.text.truncate(self.cur.start as usize);
                self.spans.truncate(self.cur.span0 as usize);
                self.cells.truncate(row.cell0 as usize);
                self.rows.pop();
            } else {
                self.cur.end = self.pos();
                self.blocks.push(self.cur);
                self.text.push(10);
            }
            self.cur = Block::default();
        }
    }

    /// Work out column widths, or unfold the table into paragraphs when it is really
    /// page layout and would be unreadable as narrow columns.
    pub fn table_end(&mut self) {
        self.row_end();
        let rows = &self.rows[self.table_row0..];
        if rows.is_empty() {
            return;
        }
        let cells = &self.cells[rows[0].cell0 as usize..];
        let cols = cells.iter().map(|c| c.col + c.span).max().unwrap_or(1) as usize;
        let longest = cells.iter().map(|c| c.end - c.start).max().unwrap_or(0);
        let picture = self.spans.iter().rev().take_while(|s| s.start >= cells[0].start).any(|s| s.flags & IMAGE != 0);
        if cols == 1 || cols > 12 || longest > 1200 || (picture && cols < 4) {
            // Rebuild everything since the table began. Other paragraphs may sit between
            // the rows, and one span may cover several lines of a cell.
            let old: Vec<Block> = self.blocks.drain(self.table_block0..).collect();
            let spans: Vec<Span> = self.spans.drain(self.table_span0..).collect();
            for b in old {
                if b.kind != Kind::Row {
                    self.unfold(b, &spans);
                    continue;
                }
                let row = self.rows[b.data as usize];
                let mut lead = b;
                for k in row.cell0 as usize..row.cell0 as usize + row.cells as usize {
                    let c = self.cells[k];
                    let mut a = c.start;
                    while a < c.end {
                        let line = &self.text[a as usize..c.end as usize];
                        let n = line.iter().position(|&u| u == 10).unwrap_or(line.len()) as u32;
                        let only = (n == 1 && line[0] == OBJ).then(|| spans.iter().find(|s| s.start == a && s.flags & IMAGE != 0)).flatten().map(|s| s.link);
                        if n > 0 {
                            let kind = if only.is_some() { Kind::Image } else { Kind::Para };
                            self.unfold(Block { start: a, end: a + n, kind, data: only.unwrap_or(NONE), gap: lead.gap, flags: lead.flags, indent: 0, ..Block::default() }, &spans);
                            (lead.gap, lead.flags) = (0, 0);
                        }
                        a += n + 1;
                    }
                }
            }
            self.rows.truncate(self.table_row0);
        } else {
            // Weight each column by its longest cell, softened so one long column does
            // not starve the rest.
            let mut w = vec![4f32; cols];
            for c in cells.iter().filter(|c| c.span == 1) {
                let n = (c.end - c.start) as f32;
                let v = &mut w[c.col as usize];
                *v = v.max(if n < 24.0 { n } else { 24.0 + (n - 24.0).sqrt() * 3.0 });
            }
            self.tables.push(w.iter().map(|v| *v as u16).collect());
            self.table_row0 = self.rows.len();
        }
    }

    /// Add a finished block with its share of `spans`.
    fn unfold(&mut self, mut b: Block, spans: &[Span]) {
        b.span0 = self.spans.len() as u32;
        // Picture blocks carry their picture themselves.
        if !matches!(b.kind, Kind::Image | Kind::Page) {
            let own = spans.iter().filter(|s| s.start < b.end && s.end > b.start);
            self.spans.extend(own.map(|s| Span { start: s.start.max(b.start), end: s.end.min(b.end), ..*s }));
        }
        self.blocks.push(b);
    }

    pub fn finish(&mut self) {
        self.end();
        self.table_end();
        self.end();
    }
}

/// UTF-8 to UTF-16. Plain letters, which are nearly everything, are widened in bulk.
fn append(out: &mut Vec<u16>, mut s: &str) {
    while !s.is_empty() {
        let b = s.as_bytes();
        // Eight letters at a time.
        let mut n = b.as_chunks::<8>().0.iter().take_while(|c| u64::from_ne_bytes(**c) & 0x8080_8080_8080_8080 == 0).count() * 8;
        n += b[n..].iter().take_while(|c| **c < 0x80).count();
        out.extend(b[..n].iter().map(|c| *c as u16));
        s = &s[n..];
        let n = s.bytes().position(|c| c < 0x80).unwrap_or(s.len());
        out.extend(s[..n].encode_utf16());
        s = &s[n..];
    }
}

/// Joins chapters into one document and resolves every link and contents entry.
pub struct Assembly {
    pub doc: Doc,
    pub image_keys: Vec<String>,
    anchors: Map<String, u32>,
}

impl Assembly {
    pub fn new(format: &'static str, parts: Vec<Builder>) -> Assembly {
        let sum = |f: fn(&Builder) -> usize| parts.iter().map(f).sum::<usize>();
        let mut text = Vec::with_capacity(sum(|p| p.text.len()));
        let mut blocks: Vec<Block> = Vec::with_capacity(sum(|p| p.blocks.len()));
        let mut spans = Vec::with_capacity(sum(|p| p.spans.len()));
        let mut cells = Vec::with_capacity(sum(|p| p.cells.len()));
        let mut rows = Vec::with_capacity(sum(|p| p.rows.len()));
        let mut tables = Vec::new();
        let mut markers: Vec<Box<str>> = Vec::new();
        let mut raw_links: Vec<String> = Vec::new();
        let mut image_keys: Vec<String> = Vec::new();
        let mut image_ids: Map<String, u32> = Map::default();
        let mut anchors = Map::with_capacity_and_hasher(sum(|p| p.anchors.len()), Default::default());
        let mut title = String::new();
        for p in parts {
            if title.is_empty() {
                title = p.title;
            }
            let at = text.len() as u32;
            let (s0, c0, r0, t0, m0, l0) = (spans.len() as u32, cells.len() as u32, rows.len() as u32, tables.len() as u32, markers.len() as u32, raw_links.len() as u32);
            let img: Vec<u32> = p
                .images
                .into_iter()
                .map(|k| {
                    *image_ids.entry(k).or_insert_with_key(|k| {
                        image_keys.push(k.clone());
                        image_keys.len() as u32 - 1
                    })
                })
                .collect();
            for (k, v) in p.anchors {
                anchors.entry(k).or_insert(v + at);
            }
            text.extend_from_slice(&p.text);
            blocks.extend(p.blocks.into_iter().map(|mut b| {
                b.start += at;
                b.end += at;
                b.span0 += s0;
                if b.data != NONE {
                    b.data = match b.kind {
                        Kind::Image | Kind::Page => img.get(b.data as usize).copied().unwrap_or(b.data),
                        Kind::Row => b.data + r0,
                        _ => b.data + m0,
                    };
                }
                b
            }));
            spans.extend(p.spans.into_iter().map(|mut s| {
                s.start += at;
                s.end += at;
                if s.link != NONE {
                    s.link = if s.flags & IMAGE != 0 { img[s.link as usize] } else { s.link + l0 };
                }
                s
            }));
            cells.extend(p.cells.into_iter().map(|c| Cell { start: c.start + at, end: c.end + at, ..c }));
            rows.extend(p.rows.into_iter().map(|r| Row { table: r.table + t0, cell0: r.cell0 + c0, ..r }));
            tables.extend(p.tables);
            markers.extend(p.markers);
            raw_links.extend(p.links);
        }
        let end = (text.len() as u32).saturating_sub(1);
        let links = raw_links
            .into_iter()
            .map(|l| {
                if let Some(&p) = anchors.get(&l) {
                    Link::Pos(p.min(end))
                } else if is_external(&l) {
                    Link::Url(l.into())
                } else if let Some(&p) = l.split_once('#').and_then(|(f, _)| anchors.get(f)) {
                    Link::Pos(p.min(end))
                } else {
                    Link::Dead
                }
            })
            .collect();
        let mut doc = Doc {
            title,
            author: String::new(),
            lang: String::new(),
            format,
            text,
            blocks,
            spans,
            links,
            toc: Vec::new(),
            markers,
            rows,
            cells,
            tables,
            images: image_keys.len() as u32,
            cover: None,
            indented: false,
            dense: false,
            res: Box::new(NoResources),
        };
        normalize(&mut doc);
        Assembly { doc, image_keys, anchors }
    }

    pub fn anchor(&self, key: &str) -> Option<u32> {
        let end = self.doc.len().saturating_sub(1);
        self.anchors.get(key).or_else(|| key.split_once('#').and_then(|(f, _)| self.anchors.get(f))).map(|p| (*p).min(end))
    }

    pub fn add_toc(&mut self, title: &str, depth: u8, key: &str) {
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some(pos) = self.anchor(key)
            && !title.is_empty()
        {
            self.doc.toc.push(Toc { title, depth, pos });
        }
    }

    pub fn finish(mut self, res: Box<dyn Resources>) -> Doc {
        self.doc.res = res;
        // A contents list with fewer than two entries does not help anyone navigate.
        if self.doc.toc.len() < 2 {
            let found = toc_from_headings(&self.doc);
            if found.len() > self.doc.toc.len() {
                self.doc.toc = found;
            }
        }
        let min = self.doc.toc.iter().map(|t| t.depth).min().unwrap_or(0);
        for t in &mut self.doc.toc {
            t.depth -= min;
        }
        self.doc
    }
}

pub fn is_external(l: &str) -> bool {
    ["http://", "https://", "mailto:"].iter().any(|p| l.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p)))
}

/// Make body text exactly 1.0 whatever font size the publisher picked, find out how the
/// book separates paragraphs, and mark opening paragraphs.
fn normalize(d: &mut Doc) {
    let mut hist = [0u64; 256];
    let (mut paras, mut ind) = (0u32, 0u32);
    for b in d.blocks.iter().filter(|b| b.kind == Kind::Para) {
        hist[b.scale as usize] += (b.end - b.start) as u64;
        if b.align == Align::Auto && b.end - b.start > 40 {
            paras += 1;
            ind += (b.indent != INDENT_UNSET && b.indent > 2) as u32;
        }
    }
    d.indented = paras > 0 && ind * 10 >= paras * 3;
    let base = hist.iter().enumerate().max_by_key(|(_, n)| **n).filter(|(_, n)| **n > 0).map_or(SCALE_ONE as usize, |(i, _)| i);
    if base != SCALE_ONE as usize && base > 0 {
        let fix = |s: u8| ((s as usize * SCALE_ONE as usize + base / 2) / base).clamp(32, 192) as u8;
        d.blocks.iter_mut().for_each(|b| b.scale = fix(b.scale));
        d.spans.iter_mut().for_each(|s| s.scale = fix(s.scale));
    }
    let sample = d.text.iter().step_by(d.text.len() / 4096 + 1);
    let (n, wide) = sample.fold((0u32, 0u32), |(n, w), c| (n + 1, w + (*c >= 0x2E80 && *c < 0xFB00) as u32));
    d.dense = wide * 6 > n;
    let mut first = true;
    for b in &mut d.blocks {
        if first && b.kind == Kind::Para {
            b.flags |= F_FIRST;
        }
        first = !matches!(b.kind, Kind::Para | Kind::Pre | Kind::Row);
    }
}

pub fn toc_from_headings(d: &Doc) -> Vec<Toc> {
    let mut out: Vec<Toc> = Vec::new();
    for b in &d.blocks {
        if let Kind::Heading(n) = b.kind
            && n <= 3
        {
            let t = d.string(b.start, b.end.min(b.start + 160));
            let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
            if !t.is_empty() {
                out.push(Toc { title: t, depth: n.max(1) - 1, pos: b.start });
            }
        }
    }
    if out.is_empty() {
        // Converted books often mark chapters with nothing but a bold line.
        for b in d.blocks.iter().filter(|b| b.kind == Kind::Para && b.end - b.start < 70) {
            let t = d.string(b.start, b.end);
            if crate::formats::text::is_chapter(t.lines().next().unwrap_or("")) {
                out.push(Toc { title: t.split_whitespace().collect::<Vec<_>>().join(" "), depth: 0, pos: b.start });
            }
        }
    }
    out
}
