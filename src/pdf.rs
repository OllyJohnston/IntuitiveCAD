//! Writes pages as a PDF file, with the same letters as in the app.
//!
//! Everything is in points, of which there are 72 to an inch, from the top left corner of a page.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily};
use glam::{DVec2, dvec2};
use miniz_oxide::deflate::compress_to_vec_zlib;
use skrifa::instance::{LocationRef, Size};
use skrifa::{FontRef, GlyphId, MetadataProvider};

/// An upright sheet of A4.
pub const PAPER: DVec2 = dvec2(595.0, 842.0);
/// How hard to try to make a file small, up to 10.
const EFFORT: u8 = 6;
/// How thick the outline is that makes letters bold, as a part of how large they are.
const BOLDNESS: f64 = 0.03;
/// What PDF counts the sizes of letters in, for each unit of their size.
const EM: f32 = 1000.0;

/// How much red, green and blue there is, up to 255.
pub type Color = [u8; 3];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub size: f64,
    pub color: Color,
    pub is_bold: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Words {
        /// Where the line that they stand on starts.
        at: DVec2,
        words: String,
        style: Style,
        /// Whether they run up the page rather than across it.
        is_upright: bool,
    },
    Box {
        min: DVec2,
        size: DVec2,
        fill: Option<Color>,
        /// How thick the line around it is.
        edge: Option<(f64, Color)>,
    },
    Line {
        ends: [DVec2; 2],
        width: f64,
        color: Color,
    },
}

/// What is on a page, from the back to the front.
pub type Page = Vec<Mark>;

/// The letters to write with. Those that one font does not have come from the next.
pub struct Fonts(Vec<Arc<FontData>>);

impl Fonts {
    pub fn new() -> Self {
        let mut own = FontDefinitions::default();
        let names = own.families.remove(&FontFamily::Proportional);
        let names = names.unwrap_or_default().into_iter();
        Self(
            names
                .filter_map(|name| own.font_data.remove(&name))
                .collect(),
        )
    }

    fn fonts(&self) -> Vec<FontRef<'_>> {
        let fonts = self.0.iter();
        let fonts = fonts.map(|own| FontRef::from_index(own.font.as_ref().as_ref(), own.index));
        fonts.filter_map(Result::ok).collect()
    }

    /// How far some words reach.
    pub fn width(&self, words: &str, size: f64) -> f64 {
        let fonts = self.fonts();
        let letters = letters(&fonts, words);
        let widths = letters.map(|own| f64::from(advance(&fonts[own.font], own.glyph)));
        widths.sum::<f64>() * size / f64::from(EM)
    }
}

/// One letter as it is in one of the fonts.
#[derive(Clone, Copy)]
struct Letter {
    font: usize,
    glyph: GlyphId,
    letter: char,
}

/// Leaves out whatever is in none of the fonts, unless there is a question mark to go there.
fn letters(fonts: &[FontRef<'_>], words: &str) -> impl Iterator<Item = Letter> {
    let find = |letter: char| {
        let mut fonts = fonts.iter().enumerate();
        fonts.find_map(|(font, own)| {
            let glyph = own.charmap().map(letter)?;
            Some(Letter {
                font,
                glyph,
                letter,
            })
        })
    };
    let words = words.chars();
    let words = words.map(|own| if own.is_whitespace() { ' ' } else { own });
    words.filter_map(move |own| find(own).or_else(|| find('?')))
}

fn advance(font: &FontRef<'_>, glyph: GlyphId) -> f32 {
    let metrics = font.glyph_metrics(Size::new(EM), LocationRef::default());
    metrics.advance_width(glyph).unwrap_or_default()
}

/// The whole file, for a document with this title.
pub fn document(title: &str, pages: &[Page], fonts: &Fonts) -> Vec<u8> {
    let fonts = fonts.fonts();
    let mut used = vec![BTreeMap::new(); fonts.len()];
    let contents = pages.iter();
    let contents: Vec<_> = contents.map(|page| draw(page, &fonts, &mut used)).collect();

    let mut file = File::default();
    let [catalog, tree, info] = [(); 3].map(|()| file.reserve());
    let mut resources = String::new();
    for (index, (font, used)) in fonts.iter().zip(&used).enumerate() {
        if !used.is_empty() {
            let font = add_font(&mut file, font, index, used);
            let _ = write!(resources, "/F{index} {font} 0 R ");
        }
    }
    let mut kids = String::new();
    for content in contents {
        let content = file.add_stream("", content.as_bytes());
        let DVec2 { x, y } = PAPER;
        let page = file.add(&format!(
            "<</Type/Page/Parent {tree} 0 R/MediaBox[0 0 {x} {y}]\
             /Resources<</Font<<{resources}>>>>/Contents {content} 0 R>>"
        ));
        let _ = write!(kids, "{page} 0 R ");
    }
    let count = pages.len();
    file.put(catalog, &format!("<</Type/Catalog/Pages {tree} 0 R>>"));
    file.put(tree, &format!("<</Type/Pages/Kids[{kids}]/Count {count}>>"));
    let title = title
        .encode_utf16()
        .fold("FEFF".to_owned(), |mut all, own| {
            let _ = write!(all, "{own:04X}");
            all
        });
    file.put(info, &format!("<</Title<{title}>/Producer(IntuitiveCAD)>>"));
    file.finished(catalog, info)
}

/// What draws a page, taking note of which letters of each font that takes.
fn draw(page: &Page, fonts: &[FontRef<'_>], used: &mut [BTreeMap<GlyphId, char>]) -> String {
    let mut all = String::new();
    // Up is down in there.
    let point = |own: DVec2| format!("{:.3} {:.3}", own.x, PAPER.y - own.y);
    let color = |own: Color| {
        let [r, g, b] = own.map(|own| f64::from(own) / 255.0);
        format!("{r:.3} {g:.3} {b:.3}")
    };
    for mark in page {
        let _ = match mark {
            Mark::Words {
                at,
                words,
                style,
                is_upright,
            } => {
                let (size, ink) = (style.size, color(style.color));
                let turn = if *is_upright { "0 1 -1 0" } else { "1 0 0 1" };
                let (mode, outline) = if style.is_bold {
                    (2, size * BOLDNESS)
                } else {
                    (0, 0.0)
                };
                let mut shown = String::new();
                let mut font_now = None;
                for own in letters(fonts, words) {
                    used[own.font].insert(own.glyph, own.letter);
                    if font_now != Some(own.font) {
                        let end = font_now.map_or("", |_| ">Tj ");
                        let _ = write!(shown, "{end}/F{} {size:.3} Tf <", own.font);
                        font_now = Some(own.font);
                    }
                    let _ = write!(shown, "{:04X}", own.glyph.to_u32());
                }
                if font_now.is_none() {
                    continue;
                }
                writeln!(
                    all,
                    "BT {ink} rg {ink} RG {mode} Tr {outline:.3} w {turn} {} Tm {shown}>Tj ET",
                    point(*at)
                )
            }
            Mark::Box {
                min,
                size,
                fill,
                edge,
            } => {
                let fill = fill.map(|own| format!("{} rg ", color(own)));
                let edge = edge.map(|(width, own)| format!("{} RG {width:.3} w ", color(own)));
                let how = match (&fill, &edge) {
                    (Some(_), Some(_)) => "B",
                    (Some(_), None) => "f",
                    (None, Some(_)) => "S",
                    (None, None) => continue,
                };
                let (fill, edge) = (fill.unwrap_or_default(), edge.unwrap_or_default());
                let corner = point(dvec2(min.x, min.y + size.y));
                writeln!(
                    all,
                    "{fill}{edge}{corner} {:.3} {:.3} re {how}",
                    size.x, size.y
                )
            }
            Mark::Line {
                ends: [from, to],
                width,
                color: ink,
            } => writeln!(
                all,
                "{} RG {width:.3} w {} m {} l S",
                color(*ink),
                point(*from),
                point(*to)
            ),
        };
    }
    all
}

/// Adds a font with all that a reader needs to know about the letters `used`. Returns its number.
fn add_font(
    file: &mut File,
    font: &FontRef<'_>,
    index: usize,
    used: &BTreeMap<GlyphId, char>,
) -> usize {
    let data = font.data().as_bytes();
    let program = file.add_stream(&format!("/Length1 {}", data.len()), data);
    let metrics = font.metrics(Size::new(EM), LocationRef::default());
    let bounds = metrics.bounds.unwrap_or_default();
    let name = format!("AppFont{index}");
    let descriptor = file.add(&format!(
        "<</Type/FontDescriptor/FontName/{name}/Flags 4/FontBBox[{:.0} {:.0} {:.0} {:.0}]\
         /ItalicAngle 0/Ascent {:.0}/Descent {:.0}/CapHeight {:.0}/StemV 80/FontFile2 {program} 0 R>>",
        bounds.x_min,
        bounds.y_min,
        bounds.x_max,
        bounds.y_max,
        metrics.ascent,
        metrics.descent,
        metrics.cap_height.unwrap_or(metrics.ascent),
    ));
    let mut widths = String::new();
    let mut meanings = String::new();
    for (glyph, letter) in used {
        let _ = write!(widths, "{}[{:.0}]", glyph.to_u32(), advance(font, *glyph));
        let _ = write!(meanings, "1 beginbfchar <{:04X}> <", glyph.to_u32());
        for own in letter.encode_utf16(&mut [0; 2]) {
            let _ = write!(meanings, "{own:04X}");
        }
        meanings += "> endbfchar\n";
    }
    let letters = file.add(&format!(
        "<</Type/Font/Subtype/CIDFontType2/BaseFont/{name}/CIDToGIDMap/Identity/W[{widths}]\
         /CIDSystemInfo<</Registry(Adobe)/Ordering(Identity)/Supplement 0>>\
         /FontDescriptor {descriptor} 0 R>>"
    ));
    // This is what lets the words be searched and copied.
    let meanings = file.add_stream(
        "",
        format!(
            "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
             /CIDSystemInfo <</Registry(Adobe)/Ordering(UCS)/Supplement 0>> def\n\
             /CMapName /Adobe-Identity-UCS def /CMapType 2 def\n\
             1 begincodespacerange <0000> <FFFF> endcodespacerange\n\
             {meanings}endcmap CMapName currentdict /CMap defineresource pop end end"
        )
        .as_bytes(),
    );
    file.add(&format!(
        "<</Type/Font/Subtype/Type0/BaseFont/{name}/Encoding/Identity-H\
         /DescendantFonts[{letters} 0 R]/ToUnicode {meanings} 0 R>>"
    ))
}

/// The numbered things that a PDF file is made of. They count from one.
#[derive(Default)]
struct File(Vec<Vec<u8>>);

impl File {
    /// Takes a number for something that is still to come.
    fn reserve(&mut self) -> usize {
        self.0.push(Vec::new());
        self.0.len()
    }

    fn put(&mut self, number: usize, what: &str) {
        self.0[number - 1] = what.into();
    }

    fn add(&mut self, what: &str) -> usize {
        self.0.push(what.into());
        self.0.len()
    }

    fn add_stream(&mut self, more: &str, contents: &[u8]) -> usize {
        let packed = compress_to_vec_zlib(contents, EFFORT);
        let length = packed.len();
        let start = format!("<</Length {length}/Filter/FlateDecode{more}>>\nstream\n");
        self.0
            .push([start.as_bytes(), &packed, b"\nendstream"].concat());
        self.0.len()
    }

    /// Everything one after the other, and where to find each.
    fn finished(self, catalog: usize, info: usize) -> Vec<u8> {
        // The second line tells whatever moves the file about that it is no plain text.
        let mut file = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let count = self.0.len() + 1;
        let mut table = format!("xref\n0 {count}\n0000000000 65535 f \n");
        for (index, own) in self.0.iter().enumerate() {
            let _ = writeln!(table, "{:010} 00000 n ", file.len());
            file.extend(format!("{} 0 obj\n", index + 1).as_bytes());
            file.extend(own);
            file.extend(b"\nendobj\n");
        }
        let start = file.len();
        file.extend(table.as_bytes());
        let end = format!(
            "trailer\n<</Size {count}/Root {catalog} 0 R/Info {info} 0 R>>\n\
             startxref\n{start}\n%%EOF\n"
        );
        file.extend(end.as_bytes());
        file
    }
}

#[cfg(test)]
mod tests {
    use miniz_oxide::inflate::decompress_to_vec_zlib;

    use super::*;

    fn words(words: &str) -> Mark {
        Mark::Words {
            at: dvec2(72.0, 100.0),
            words: words.into(),
            style: Style {
                size: 12.0,
                color: [255, 0, 0],
                is_bold: false,
            },
            is_upright: false,
        }
    }

    /// Everything in a file by its number, going by the table at its end.
    fn read(file: &[u8]) -> Vec<Vec<u8>> {
        let find = |file: &[u8], what: &str| {
            let mut windows = file.windows(what.len());
            windows.position(|own| own == what.as_bytes())
        };
        let text = |from: usize| String::from_utf8_lossy(&file[from..]);
        let end = file.len() - 40;
        let start = end + find(&file[end..], "startxref\n").expect("a start") + 10;
        let table = text(start).lines().next().and_then(|own| own.parse().ok());
        let table = text(table.expect("a number")).into_owned();
        assert!(table.starts_with("xref\n0 "));
        let entries = table.lines().skip(3);
        let entries = entries.take_while(|own| own.ends_with(" n "));
        let found = entries.enumerate().map(|(index, entry)| {
            assert_eq!(
                entry.len() + 1,
                20,
                "every entry is as long as it has to be"
            );
            let at: usize = entry[..10].parse().expect("where it is");
            let start = format!("{} 0 obj\n", index + 1);
            assert!(file[at..].starts_with(start.as_bytes()), "{entry}");
            let own = &file[at + start.len()..];
            own[..find(own, "\nendobj\n").expect("an end")].to_vec()
        });
        found.collect()
    }

    /// What is packed in some of those, if anything is.
    fn unpacked(own: &[u8]) -> Option<Vec<u8>> {
        let mut windows = own.windows(8);
        let start = windows.position(|own| own == b"\nstream\n")? + 8;
        let end = own.len() - b"\nendstream".len();
        Some(decompress_to_vec_zlib(&own[start..end]).expect("whole"))
    }

    #[test]
    fn a_file_has_every_page_and_only_the_fonts_it_takes() {
        let fonts = Fonts::new();
        let square = Mark::Box {
            min: dvec2(10.0, 20.0),
            size: dvec2(30.0, 40.0),
            fill: Some([0, 0, 255]),
            edge: None,
        };
        let line = Mark::Line {
            ends: [dvec2(0.0, 0.0), dvec2(595.0, 842.0)],
            width: 0.5,
            color: [0; 3],
        };
        let pages = [vec![square, line], vec![words("Süd × 2")]];
        let found = read(&document("Süd", &pages, &fonts));
        let texts: Vec<_> = found
            .iter()
            .map(|own| String::from_utf8_lossy(own).into_owned())
            .collect();
        let having = |what: &str| texts.iter().filter(|own| own.contains(what)).count();
        assert_eq!((having("/Type/Page/"), having("/Count 2")), (2, 1));
        assert_eq!(having("/FontFile2"), 1, "one font has all of that");
        assert_eq!(having("/Title<FEFF005300FC0064>"), 1);
        // Each letter by its number, with how wide it is out of a thousand.
        let widths = texts.iter().find_map(|own| own.split_once("/W["));
        let widths = widths.and_then(|(_, own)| own.split_once("]/CIDSystemInfo"));
        let widths: Vec<_> = widths.expect("widths").0.split_terminator(']').collect();
        assert_eq!(widths.len(), "Süd ×2".chars().count());
        for own in widths {
            let (glyph, width) = own.split_once('[').expect("a width");
            assert!(glyph.parse::<u16>().is_ok(), "{own}");
            assert!((100..1000).contains(&width.parse().unwrap_or(0)), "{own}");
        }
        let contents: Vec<_> = found.iter().filter_map(|own| unpacked(own)).collect();
        let shown = |what: &str| {
            let mut texts = contents.iter().map(|own| String::from_utf8_lossy(own));
            texts.any(|own| own.contains(what))
        };
        assert!(shown(
            "0.000 0.000 1.000 rg 10.000 782.000 30.000 40.000 re f"
        ));
        assert!(shown("0.000 842.000 m 595.000 0.000 l S"));
        assert!(shown("1.000 0.000 0.000 rg"));
        assert!(shown("1 0 0 1 72.000 742.000 Tm"));
        assert!(shown("> <00FC>") && shown("> <00D7>"), "it can be searched");

        let more = document(
            "",
            &[vec![words(&format!(
                "A {}",
                egui::special_emojis::OS_WINDOWS
            ))]],
            &fonts,
        );
        let fonts = read(&more)
            .iter()
            .filter(|own| String::from_utf8_lossy(own).contains("/FontFile2"))
            .count();
        assert_eq!(fonts, 2);
    }

    #[test]
    fn words_are_as_wide_as_their_letters() {
        let fonts = Fonts::new();
        let width = |words: &str| fonts.width(words, 10.0);
        assert_eq!(width(""), 0.0);
        assert!((width("ab") - width("a") - width("b")).abs() < 1e-9);
        assert!((fonts.width("ab", 20.0) - 2.0 * width("ab")).abs() < 1e-9);
        assert!((3.0..8.0).contains(&width("a")), "{}", width("a"));
        assert_eq!(width("\n"), width(" "));
        assert_eq!(width("\u{10FFFF}"), width("?"), "that is in no font");
    }
}
