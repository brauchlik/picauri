//! Comment, keywords and star rating that cameras, Windows Explorer and photo editors embed in a picture.
//! Everything is read from the first bytes of the file, so no extra network round trip is needed.

use exif::{Context, Exif, In, Tag, Value};

/// Embedded ratings at or above this many stars mark a photo as favorite.
pub const FAVORITE_MIN_STARS: u8 = 4;

const MAX_KEYWORDS: usize = 20;
const MAX_KEYWORD_LEN: usize = 60;
const XP_TITLE: Tag = Tag(Context::Tiff, 0x9c9b);
const XP_COMMENT: Tag = Tag(Context::Tiff, 0x9c9c);
const XP_KEYWORDS: Tag = Tag(Context::Tiff, 0x9c9e);
const RATING: Tag = Tag(Context::Tiff, 0x4746);
const RATING_PERCENT: Tag = Tag(Context::Tiff, 0x4749);

#[derive(Debug, Default, Clone, PartialEq)]
pub struct PhotoMeta {
    pub caption: String,
    pub keywords: Vec<String>,
    pub rating: Option<u8>,
}

impl PhotoMeta {
    pub fn is_favorite(&self) -> bool {
        self.rating.is_some_and(|r| r >= FAVORITE_MIN_STARS)
    }

    /// Keeps what `self` already has and fills the gaps from `other`.
    pub fn or(mut self, other: PhotoMeta) -> PhotoMeta {
        if self.caption.is_empty() {
            self.caption = other.caption;
        }
        for k in other.keywords {
            push_keyword(&mut self.keywords, &k);
        }
        self.rating = self.rating.or(other.rating);
        self
    }
}

const PLACEHOLDERS: [&str; 4] = ["OLYMPUS DIGITAL CAMERA", "SONY DSC", "DIGITAL CAMERA", "User comments"];

/// Trims quotes, commas, whitespace and NULs and drops the filler text some cameras write.
pub fn clean(raw: &str) -> String {
    let trimmed = raw.trim_matches(|c: char| c == '\0' || c == '"' || c == ',' || c.is_whitespace());
    if trimmed.is_empty() || PLACEHOLDERS.iter().any(|p| trimmed.eq_ignore_ascii_case(p)) {
        String::new()
    } else {
        trimmed.to_string()
    }
}

pub fn field_text(field: &exif::Field) -> String {
    let raw = match &field.value {
        Value::Ascii(chunks) => chunks
            .iter()
            .filter_map(|c| {
                let s = clean(&String::from_utf8_lossy(c));
                if s.is_empty() { None } else { Some(s) }
            })
            .collect::<Vec<_>>()
            .join(" "),
        _ => field.display_value().to_string(),
    };
    clean(&raw)
}

fn push_keyword(list: &mut Vec<String>, raw: &str) {
    let k = raw.trim();
    if k.is_empty()
        || k.chars().count() > MAX_KEYWORD_LEN
        || k.chars().any(|c| c.is_control())
        || list.len() >= MAX_KEYWORDS
        || list.iter().any(|e| e.eq_ignore_ascii_case(k))
    {
        return;
    }
    list.push(k.to_string());
}

fn utf16(bytes: &[u8], little_endian: bool) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| if little_endian { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
        .collect();
    String::from_utf16_lossy(&units)
}

fn field_bytes(exif: &Exif, tag: Tag) -> Option<&[u8]> {
    match &exif.get_field(tag, In::PRIMARY)?.value {
        Value::Byte(b) => Some(b.as_slice()),
        Value::Undefined(b, _) => Some(b.as_slice()),
        _ => None,
    }
}

/// Windows Explorer ("Details" tab) stores its text fields as UTF-16LE.
fn xp_raw(exif: &Exif, tag: Tag) -> String {
    field_bytes(exif, tag).map(|b| utf16(b, true)).unwrap_or_default()
}

/// The first 8 bytes name the character set; cameras fill the rest with blanks surprisingly often.
fn user_comment(exif: &Exif) -> String {
    let Some(bytes) = field_bytes(exif, Tag::UserComment) else {
        return String::new();
    };
    if bytes.len() <= 8 {
        return String::new();
    }
    let (code, body) = bytes.split_at(8);
    let text = if code.starts_with(b"UNICODE") {
        utf16(body, exif.little_endian())
    } else if code.starts_with(b"JIS") {
        return String::new();
    } else {
        String::from_utf8_lossy(body).into_owned()
    };
    let text = clean(&text);
    if text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
        String::new()
    } else {
        text
    }
}

fn exif_rating(exif: &Exif) -> Option<u8> {
    let stars = exif.get_field(RATING, In::PRIMARY).and_then(|f| f.value.get_uint(0));
    if let Some(s @ 1..=5) = stars {
        return Some(s as u8);
    }
    let percent = exif.get_field(RATING_PERCENT, In::PRIMARY).and_then(|f| f.value.get_uint(0))?;
    match percent {
        0 => None,
        1..=12 => Some(1),
        13..=37 => Some(2),
        38..=62 => Some(3),
        63..=87 => Some(4),
        _ => Some(5),
    }
}

/// Caption order: ImageDescription, Explorer comment, Explorer title, UserComment.
pub fn from_exif(exif: &Exif) -> PhotoMeta {
    let description = exif
        .get_field(Tag::ImageDescription, In::PRIMARY)
        .map(field_text)
        .unwrap_or_default();
    let caption = [
        description,
        clean(&xp_raw(exif, XP_COMMENT)),
        clean(&xp_raw(exif, XP_TITLE)),
        user_comment(exif),
    ]
    .into_iter()
    .find(|s| !s.is_empty())
    .unwrap_or_default();

    let mut keywords = Vec::new();
    for k in xp_raw(exif, XP_KEYWORDS).trim_matches('\0').split(';') {
        push_keyword(&mut keywords, k);
    }
    PhotoMeta { caption, keywords, rating: exif_rating(exif) }
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn xml_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|&e| e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn xmp_packet(bytes: &[u8]) -> Option<String> {
    let start = find_bytes(bytes, b"<x:xmpmeta")?;
    let tail = &bytes[start..];
    let end = find_bytes(tail, b"</x:xmpmeta>").map(|e| e + 12).unwrap_or(tail.len());
    Some(String::from_utf8_lossy(&tail[..end]).into_owned())
}

/// Items of an XMP property as (attributes of `<rdf:li>`, text); a plain text property gives one item.
fn xmp_items(xmp: &str, name: &str) -> Vec<(String, String)> {
    let open = format!("<{name}");
    let mut items = Vec::new();
    let Some(start) = xmp.find(&open) else {
        return items;
    };
    let after = &xmp[start + open.len()..];
    let Some(tag_end) = after.find('>') else {
        return items;
    };
    if after[..tag_end].ends_with('/') {
        return items;
    }
    let body = &after[tag_end + 1..];
    let body = &body[..body.find(&format!("</{name}>")).unwrap_or(body.len())];
    if !body.contains("<rdf:li") {
        if !body.contains('<') {
            items.push((String::new(), xml_unescape(body.trim())));
        }
        return items;
    }
    let mut rest = body;
    while let Some(i) = rest.find("<rdf:li") {
        let li = &rest[i + 7..];
        let Some(gt) = li.find('>') else { break };
        let attrs = li[..gt].to_string();
        let text_and_after = &li[gt + 1..];
        let end = text_and_after.find("</rdf:li>").unwrap_or(text_and_after.len());
        if !attrs.ends_with('/') {
            items.push((attrs, xml_unescape(text_and_after[..end].trim())));
        }
        rest = &text_and_after[end.min(text_and_after.len())..];
    }
    items
}

/// Language alternative: the default language wins, otherwise the first entry.
fn xmp_text(xmp: &str, name: &str) -> String {
    let items = xmp_items(xmp, name);
    let pick = items.iter().find(|(a, _)| a.contains("x-default")).or_else(|| items.first());
    pick.map(|(_, t)| clean(t)).unwrap_or_default()
}

fn xmp_rating(xmp: &str) -> Option<u8> {
    let raw = xmp
        .find("xmp:Rating=\"")
        .map(|i| {
            let v = &xmp[i + 12..];
            v[..v.find('"').unwrap_or(0)].to_string()
        })
        .or_else(|| xmp_items(xmp, "xmp:Rating").into_iter().next().map(|(_, t)| t))?;
    match raw.trim().parse::<i32>().ok()? {
        s @ 1..=5 => Some(s as u8),
        _ => None,
    }
}

fn latin1_or_utf8(v: &[u8], utf8: bool) -> String {
    match std::str::from_utf8(v) {
        Ok(s) => s.to_string(),
        Err(_) if utf8 => String::from_utf8_lossy(v).into_owned(),
        Err(_) => v.iter().map(|&b| b as char).collect(),
    }
}

fn iptc_records(data: &[u8]) -> (String, Vec<String>) {
    let (mut i, mut utf8) = (0, false);
    let (mut caption, mut keywords) = (String::new(), Vec::new());
    while i + 5 <= data.len() && data[i] == 0x1c {
        let (record, dataset) = (data[i + 1], data[i + 2]);
        let len = u16::from_be_bytes([data[i + 3], data[i + 4]]) as usize;
        if len & 0x8000 != 0 || i + 5 + len > data.len() {
            break;
        }
        let value = &data[i + 5..i + 5 + len];
        match (record, dataset) {
            (1, 90) => utf8 = value == b"\x1b%G",
            (2, 120) => caption = clean(&latin1_or_utf8(value, utf8)),
            (2, 25) => push_keyword(&mut keywords, &latin1_or_utf8(value, utf8)),
            _ => {}
        }
        i += 5 + len;
    }
    (caption, keywords)
}

/// Walks the Photoshop image resources of an APP13 segment to the IPTC block (resource 0x0404).
fn photoshop_iptc(mut d: &[u8]) -> Option<(String, Vec<String>)> {
    while d.len() >= 12 && &d[..4] == b"8BIM" {
        let id = u16::from_be_bytes([d[4], d[5]]);
        let name_len = d[6] as usize;
        let size_at = 6 + ((1 + name_len + 1) & !1);
        let size = u32::from_be_bytes(d.get(size_at..size_at + 4)?.try_into().ok()?) as usize;
        let data = d.get(size_at + 4..size_at + 4 + size)?;
        if id == 0x0404 {
            return Some(iptc_records(data));
        }
        d = d.get(size_at + 4 + ((size + 1) & !1)..)?;
    }
    None
}

fn iptc_meta(bytes: &[u8]) -> (String, Vec<String>) {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return Default::default();
    }
    let mut i = 2;
    while i + 4 <= bytes.len() && bytes[i] == 0xff {
        let marker = bytes[i + 1];
        if marker == 0xff {
            i += 1;
            continue;
        }
        if marker == 0xda || marker == 0xd9 {
            break;
        }
        if marker == 0x01 || (0xd0..=0xd8).contains(&marker) {
            i += 2;
            continue;
        }
        let len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
        if len < 2 || i + 2 + len > bytes.len() {
            break;
        }
        let segment = &bytes[i + 4..i + 2 + len];
        if marker == 0xed {
            if let Some(found) = segment.strip_prefix(b"Photoshop 3.0\0").and_then(photoshop_iptc) {
                return found;
            }
        }
        i += 2 + len;
    }
    Default::default()
}

/// Caption order: XMP description, IPTC caption, XMP title.
pub fn from_embedded(bytes: &[u8]) -> PhotoMeta {
    let (iptc_caption, iptc_keywords) = iptc_meta(bytes);
    let mut meta = PhotoMeta::default();
    let (mut description, mut title) = (String::new(), String::new());
    if let Some(xmp) = xmp_packet(bytes) {
        description = xmp_text(&xmp, "dc:description");
        title = xmp_text(&xmp, "dc:title");
        for (_, k) in xmp_items(&xmp, "dc:subject") {
            push_keyword(&mut meta.keywords, &k);
        }
        meta.rating = xmp_rating(&xmp);
    }
    meta.caption = [description, iptc_caption, title].into_iter().find(|s| !s.is_empty()).unwrap_or_default();
    for k in iptc_keywords {
        push_keyword(&mut meta.keywords, &k);
    }
    meta
}

#[cfg(test)]
mod tests {
    use super::*;

    type Entry = (u16, u16, Vec<u8>);

    fn ifd_data_len(entries: &[Entry]) -> usize {
        entries.iter().filter(|e| e.2.len() > 4).map(|e| (e.2.len() + 1) & !1).sum()
    }

    /// Little-endian TIFF with the entries in IFD0 and `exif_entries` in a linked Exif IFD.
    fn tiff(mut entries: Vec<Entry>, exif_entries: Vec<Entry>) -> Vec<u8> {
        let size_of = |e: &[Entry]| 2 + 12 * e.len() + 4 + ifd_data_len(e);
        if !exif_entries.is_empty() {
            let ptr = (8 + size_of(&entries) + 12) as u32;
            entries.push((0x8769, 4, ptr.to_le_bytes().to_vec()));
        }
        entries.sort_by_key(|e| e.0);
        let mut out = b"II*\0\x08\0\0\0".to_vec();
        for block in [&entries, &exif_entries] {
            if block.is_empty() {
                continue;
            }
            let base = out.len();
            let mut data_at = base + 2 + 12 * block.len() + 4;
            let mut table = (block.len() as u16).to_le_bytes().to_vec();
            let mut data = Vec::new();
            for (tag, typ, bytes) in block.iter() {
                let unit = match typ { 3 => 2, 4 => 4, _ => 1 };
                table.extend(tag.to_le_bytes());
                table.extend(typ.to_le_bytes());
                table.extend(((bytes.len() / unit) as u32).to_le_bytes());
                if bytes.len() <= 4 {
                    let mut v = bytes.clone();
                    v.resize(4, 0);
                    table.extend(v);
                } else {
                    table.extend((data_at as u32).to_le_bytes());
                    data.extend(bytes);
                    if bytes.len() % 2 == 1 {
                        data.push(0);
                    }
                    data_at += (bytes.len() + 1) & !1;
                }
            }
            table.extend(0u32.to_le_bytes());
            out.extend(table);
            out.extend(data);
        }
        out
    }

    fn exif_of(entries: Vec<Entry>, exif_entries: Vec<Entry>) -> Exif {
        exif::Reader::new().read_raw(tiff(entries, exif_entries)).unwrap()
    }

    fn utf16le(s: &str) -> Vec<u8> {
        s.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect()
    }

    fn user_comment_bytes(code: &[u8; 8], body: &[u8]) -> Vec<u8> {
        [code.as_slice(), body].concat()
    }

    #[test]
    fn caption_prefers_image_description_then_explorer_then_user_comment() {
        let all = exif_of(
            vec![(0x010e, 2, b"Kapstadt\0".to_vec()), (0x9c9c, 1, utf16le("Explorer"))],
            vec![(0x9286, 7, user_comment_bytes(b"ASCII\0\0\0", b"Camera"))],
        );
        assert_eq!(from_exif(&all).caption, "Kapstadt");

        let no_description = exif_of(
            vec![(0x9c9c, 1, utf16le("Ärger am Hafen")), (0x9c9b, 1, utf16le("Titel"))],
            vec![(0x9286, 7, user_comment_bytes(b"ASCII\0\0\0", b"Camera"))],
        );
        assert_eq!(from_exif(&no_description).caption, "Ärger am Hafen");

        let only_title = exif_of(vec![(0x9c9b, 1, utf16le("Titel"))], vec![]);
        assert_eq!(from_exif(&only_title).caption, "Titel");

        let only_user = exif_of(vec![], vec![(0x9286, 7, user_comment_bytes(b"ASCII\0\0\0", b"Sonnenuntergang \0\0"))]);
        assert_eq!(from_exif(&only_user).caption, "Sonnenuntergang");
    }

    #[test]
    fn user_comment_decodes_unicode_and_ignores_blank_or_binary_fillers() {
        let unicode = exif_of(vec![], vec![(0x9286, 7, user_comment_bytes(b"UNICODE\0", &utf16le("Grüsse")))]);
        assert_eq!(from_exif(&unicode).caption, "Grüsse");

        for filler in [
            user_comment_bytes(b"ASCII\0\0\0", &[b' '; 40]),
            user_comment_bytes(b"ASCII\0\0\0", &[0u8; 40]),
            user_comment_bytes(b"\0\0\0\0\0\0\0\0", &[1, 2, 3, 4, 5]),
            user_comment_bytes(b"ASCII\0\0\0", b"User comments"),
            user_comment_bytes(b"JIS\0\0\0\0\0", b"abc"),
        ] {
            assert_eq!(from_exif(&exif_of(vec![], vec![(0x9286, 7, filler)])).caption, "");
        }
    }

    #[test]
    fn exif_keywords_and_rating_are_read() {
        let e = exif_of(vec![(0x9c9e, 1, utf16le("Safari; Löwen ;safari;;Kapstadt")), (0x4746, 3, 5u16.to_le_bytes().to_vec())], vec![]);
        let m = from_exif(&e);
        assert_eq!(m.keywords, vec!["Safari", "Löwen", "Kapstadt"]);
        assert_eq!(m.rating, Some(5));
        assert!(m.is_favorite());

        let percent = exif_of(vec![(0x4749, 3, 75u16.to_le_bytes().to_vec())], vec![]);
        assert_eq!(from_exif(&percent).rating, Some(4));
        let low = exif_of(vec![(0x4746, 3, 2u16.to_le_bytes().to_vec())], vec![]);
        assert!(!from_exif(&low).is_favorite());
    }

    const XMP: &str = r#"<?xpacket begin=''?><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF><rdf:Description xmp:Rating="4">
        <dc:title><rdf:Alt><rdf:li xml:lang="x-default">Titel &amp; Ort</rdf:li></rdf:Alt></dc:title>
        <dc:description><rdf:Alt><rdf:li xml:lang="en">English text</rdf:li><rdf:li xml:lang="x-default">Am Strand &#228;</rdf:li></rdf:Alt></dc:description>
        <dc:subject><rdf:Bag><rdf:li>Strand</rdf:li><rdf:li>Meer</rdf:li></rdf:Bag></dc:subject>
        </rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end='w'?>"#;

    #[test]
    fn xmp_gives_description_keywords_and_rating() {
        let m = from_embedded(XMP.as_bytes());
        assert_eq!(m.caption, "Am Strand ä");
        assert_eq!(m.keywords, vec!["Strand", "Meer"]);
        assert_eq!(m.rating, Some(4));
    }

    #[test]
    fn xmp_title_is_the_last_resort_and_empty_descriptions_are_skipped() {
        let xmp = r#"<x:xmpmeta><dc:title><rdf:Alt><rdf:li xml:lang="x-default">Nur Titel</rdf:li></rdf:Alt></dc:title><dc:description><rdf:Alt><rdf:li xml:lang="x-default"> </rdf:li></rdf:Alt></dc:description></x:xmpmeta>"#;
        assert_eq!(from_embedded(xmp.as_bytes()).caption, "Nur Titel");
        assert_eq!(from_embedded(b"no metadata here").caption, "");
    }

    fn jpeg_with_iptc(records: &[(u8, u8, &[u8])]) -> Vec<u8> {
        let mut iptc = Vec::new();
        for (r, d, v) in records {
            iptc.extend([0x1c, *r, *d]);
            iptc.extend((v.len() as u16).to_be_bytes());
            iptc.extend(*v);
        }
        let mut res = b"Photoshop 3.0\0".to_vec();
        res.extend(b"8BIM\x04\x04\0\0");
        res.extend((iptc.len() as u32).to_be_bytes());
        res.extend(&iptc);
        if iptc.len() % 2 == 1 {
            res.push(0);
        }
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xed];
        jpeg.extend(((res.len() + 2) as u16).to_be_bytes());
        jpeg.extend(res);
        jpeg.extend([0xff, 0xda, 0, 2]);
        jpeg
    }

    #[test]
    fn iptc_caption_and_keywords_come_from_the_photoshop_block() {
        let jpeg = jpeg_with_iptc(&[(1, 90, b"\x1b%G"), (2, 25, "Zürich".as_bytes()), (2, 25, b"See"), (2, 120, "Am See, Gr\u{fc}ezi".as_bytes())]);
        let m = from_embedded(&jpeg);
        assert_eq!(m.caption, "Am See, Grüezi");
        assert_eq!(m.keywords, vec!["Zürich", "See"]);

        let latin1 = jpeg_with_iptc(&[(2, 120, &[b'H', 0xe4, b'f', b'e', b'n'])]);
        assert_eq!(from_embedded(&latin1).caption, "Häfen");
    }

    #[test]
    fn keywords_are_deduplicated_limited_and_ranked_below_the_exif_caption() {
        let mut list = Vec::new();
        for i in 0..40 {
            push_keyword(&mut list, &format!("k{i}"));
        }
        push_keyword(&mut list, "K3");
        assert_eq!(list.len(), MAX_KEYWORDS);

        let exif_side = PhotoMeta { caption: "von EXIF".into(), keywords: vec!["a".into()], rating: None };
        let embedded = PhotoMeta { caption: "von XMP".into(), keywords: vec!["A".into(), "b".into()], rating: Some(5) };
        let merged = exif_side.or(embedded);
        assert_eq!(merged.caption, "von EXIF");
        assert_eq!(merged.keywords, vec!["a", "b"]);
        assert_eq!(merged.rating, Some(5));
    }
}
