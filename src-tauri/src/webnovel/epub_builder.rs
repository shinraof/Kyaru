use std::collections::HashMap;
use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::webnovel::sanitize::{escape_xml, sanitize_html_to_xhtml};

/// A downloaded and sanitized chapter ready to be compiled into an EPUB 3 archive.
#[derive(Debug, Clone)]
pub struct EpubChapterInput {
    pub chapter_number: u32,
    pub title: String,
    pub arc: Option<String>,
    pub source_url: String,
    pub preface_html: Option<String>,
    pub body_html: String,
    pub afterword_html: Option<String>,
}

/// Bundled illustration image inside `OEBPS/images/`.
#[derive(Debug, Clone)]
pub struct EpubImageAsset {
    /// Relative path inside `OEBPS/`, e.g. `images/img_0001.jpg`.
    pub epub_href: String,
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

/// Complete input bundle for deterministic EPUB 3 generation.
#[derive(Debug, Clone)]
pub struct EpubBuildInput {
    pub identifier: String,
    pub title: String,
    pub author: String,
    pub description: String,
    pub source_url: String,
    pub language: String,
    pub include_notes: bool,
    pub chapters: Vec<EpubChapterInput>,
    pub image_url_to_href: HashMap<String, String>,
    pub images: Vec<EpubImageAsset>,
}

const EPUB_CSS: &str = r#"@charset "UTF-8";
html {
  writing-mode: vertical-rl;
  -webkit-writing-mode: vertical-rl;
  line-break: strict;
}
body {
  margin: 0;
  padding: 0;
  line-height: 1.85;
  text-align: justify;
}
h1.wn-chapter-title {
  font-size: 1.35em;
  font-weight: 700;
  margin-block-end: 1.5em;
  line-height: 1.5;
}
p {
  margin: 0;
  text-indent: 0;
}
section.wn-preface,
section.wn-afterword {
  font-size: 0.92em;
  opacity: 0.86;
  padding-inline-start: 0.8em;
  border-inline-start: 2px solid currentColor;
  margin-block: 1.2em;
}
section.wn-preface {
  margin-block-end: 1.8em;
}
section.wn-afterword {
  margin-block-start: 1.8em;
}
hr.wn-divider {
  border: none;
  border-inline-start: 1px solid currentColor;
  opacity: 0.25;
  margin-block: 1.2em;
}
.sesame, .em-sesame, .bouten {
  text-emphasis-style: filled sesame;
  -webkit-text-emphasis-style: filled sesame;
}
.tcy {
  text-combine-upright: all;
  -webkit-text-combine: horizontal;
}
img.wn-illust {
  max-width: 100%;
  max-height: 100%;
  display: block;
  margin: 1em auto;
}
"#;

/// Builds a deterministic EPUB 3 archive in memory.
///
/// Chapter filenames are strictly `OEBPS/ch_0001.xhtml` … `OEBPS/ch_NNNN.xhtml`
/// in ascending chapter order so appending new chapters never shifts existing
/// chapter indices (`0..N-1`) and preserves Kyaru/Hoshi reading bookmarks.
pub fn build_webnovel_epub(input: &EpubBuildInput) -> Result<Vec<u8>, String> {
    if input.chapters.is_empty() {
        return Err("Cannot build EPUB with zero chapters".to_string());
    }

    let cursor = Cursor::new(Vec::<u8>::new());
    let mut zip = ZipWriter::new(cursor);

    // 1. Uncompressed `mimetype` MUST be the very first ZIP entry per EPUB 3 OCF spec.
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("mimetype", stored)
        .map_err(|e| format!("Failed to write EPUB mimetype: {e}"))?;
    zip.write_all(b"application/epub+zip")
        .map_err(|e| format!("Failed to write EPUB mimetype bytes: {e}"))?;

    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    // 2. META-INF/container.xml
    let container_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;
    zip.start_file("META-INF/container.xml", deflated)
        .map_err(|e| format!("Failed to write container.xml: {e}"))?;
    zip.write_all(container_xml.as_bytes())
        .map_err(|e| format!("Failed to write container.xml bytes: {e}"))?;

    // 3. OEBPS/style.css
    zip.start_file("OEBPS/style.css", deflated)
        .map_err(|e| format!("Failed to write style.css: {e}"))?;
    zip.write_all(EPUB_CSS.as_bytes())
        .map_err(|e| format!("Failed to write style.css bytes: {e}"))?;

    // 4. OEBPS/images/*
    for img in &input.images {
        let zip_path = format!("OEBPS/{}", img.epub_href.trim_start_matches('/'));
        zip.start_file(&zip_path, stored)
            .map_err(|e| format!("Failed to write image {zip_path}: {e}"))?;
        zip.write_all(&img.bytes)
            .map_err(|e| format!("Failed to write image bytes {zip_path}: {e}"))?;
    }

    // 5. Chapters: deterministic OEBPS/ch_0001.xhtml ...
    let mut chapter_entries: Vec<(String, String, String, Option<String>)> =
        Vec::with_capacity(input.chapters.len());

    for (idx, chapter) in input.chapters.iter().enumerate() {
        let ordinal = idx + 1;
        let item_id = format!("ch_{ordinal:04}");
        let href = format!("ch_{ordinal:04}.xhtml");
        let zip_path = format!("OEBPS/{href}");
        let xhtml = render_chapter_xhtml(
            chapter,
            &input.language,
            input.include_notes,
            &input.image_url_to_href,
        );
        zip.start_file(&zip_path, deflated)
            .map_err(|e| format!("Failed to write {zip_path}: {e}"))?;
        zip.write_all(xhtml.as_bytes())
            .map_err(|e| format!("Failed to write bytes for {zip_path}: {e}"))?;
        chapter_entries.push((item_id, href, chapter.title.clone(), chapter.arc.clone()));
    }

    // 6. OEBPS/nav.xhtml
    let nav_xhtml = render_nav_xhtml(&input.title, &input.language, &chapter_entries);
    zip.start_file("OEBPS/nav.xhtml", deflated)
        .map_err(|e| format!("Failed to write nav.xhtml: {e}"))?;
    zip.write_all(nav_xhtml.as_bytes())
        .map_err(|e| format!("Failed to write nav.xhtml bytes: {e}"))?;

    // 7. OEBPS/content.opf
    let content_opf = render_content_opf(input, &chapter_entries);
    zip.start_file("OEBPS/content.opf", deflated)
        .map_err(|e| format!("Failed to write content.opf: {e}"))?;
    zip.write_all(content_opf.as_bytes())
        .map_err(|e| format!("Failed to write content.opf bytes: {e}"))?;

    let finished = zip
        .finish()
        .map_err(|e| format!("Failed to finalize EPUB archive: {e}"))?;
    Ok(finished.into_inner())
}

fn render_chapter_xhtml(
    chapter: &EpubChapterInput,
    language: &str,
    include_notes: bool,
    image_map: &HashMap<String, String>,
) -> String {
    let title_esc = escape_xml(chapter.title.trim());
    let lang_esc = escape_xml(if language.trim().is_empty() {
        "ja"
    } else {
        language.trim()
    });

    let body_clean = sanitize_html_to_xhtml(
        &chapter.body_html,
        Some(chapter.source_url.as_str()),
        Some(image_map),
    )
    .xhtml;

    let preface_block = if include_notes {
        chapter
            .preface_html
            .as_deref()
            .map(|h| {
                sanitize_html_to_xhtml(h, Some(chapter.source_url.as_str()), Some(image_map)).xhtml
            })
            .filter(|s| !s.trim().is_empty())
            .map(|s| format!("    <section class=\"wn-preface\">\n      {s}\n    </section>\n"))
            .unwrap_or_default()
    } else {
        String::new()
    };

    let afterword_block = if include_notes {
        chapter
            .afterword_html
            .as_deref()
            .map(|h| {
                sanitize_html_to_xhtml(h, Some(chapter.source_url.as_str()), Some(image_map)).xhtml
            })
            .filter(|s| !s.trim().is_empty())
            .map(|s| format!("    <section class=\"wn-afterword\">\n      {s}\n    </section>\n"))
            .unwrap_or_default()
    } else {
        String::new()
    };

    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="{lang_esc}" lang="{lang_esc}">
  <head>
    <meta charset="UTF-8" />
    <title>{title_esc}</title>
    <link rel="stylesheet" type="text/css" href="style.css" />
  </head>
  <body>
    <h1 class="wn-chapter-title">{title_esc}</h1>
{preface_block}    <div class="wn-body">
      {body_clean}
    </div>
{afterword_block}  </body>
</html>
"#
    )
}

fn render_nav_xhtml(
    book_title: &str,
    language: &str,
    chapters: &[(String, String, String, Option<String>)],
) -> String {
    let lang_esc = escape_xml(if language.trim().is_empty() {
        "ja"
    } else {
        language.trim()
    });
    let title_esc = escape_xml(book_title.trim());

    let mut list_items = String::new();
    let has_arcs = chapters
        .iter()
        .any(|(_, _, _, arc)| arc.as_deref().is_some_and(|a| !a.trim().is_empty()));

    if !has_arcs {
        for (_, href, ch_title, _) in chapters {
            list_items.push_str(&format!(
                "        <li><a href=\"{}\">{}</a></li>\n",
                escape_xml(href),
                escape_xml(ch_title.trim())
            ));
        }
    } else {
        let mut open_arc: Option<String> = None;
        for (_, href, ch_title, arc) in chapters {
            let arc_trimmed = arc
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            if arc_trimmed != open_arc {
                if open_arc.is_some() {
                    list_items.push_str("          </ol>\n        </li>\n");
                }
                if let Some(ref arc_name) = arc_trimmed {
                    list_items.push_str(&format!(
                        "        <li>\n          <span>{}</span>\n          <ol>\n",
                        escape_xml(arc_name)
                    ));
                }
                open_arc = arc_trimmed;
            }
            if open_arc.is_some() {
                list_items.push_str(&format!(
                    "            <li><a href=\"{}\">{}</a></li>\n",
                    escape_xml(href),
                    escape_xml(ch_title.trim())
                ));
            } else {
                list_items.push_str(&format!(
                    "        <li><a href=\"{}\">{}</a></li>\n",
                    escape_xml(href),
                    escape_xml(ch_title.trim())
                ));
            }
        }
        if open_arc.is_some() {
            list_items.push_str("          </ol>\n        </li>\n");
        }
    }

    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="{lang_esc}" lang="{lang_esc}">
  <head>
    <meta charset="UTF-8" />
    <title>{title_esc}</title>
    <link rel="stylesheet" type="text/css" href="style.css" />
  </head>
  <body>
    <nav epub:type="toc" id="toc">
      <h1>目次</h1>
      <ol>
{list_items}      </ol>
    </nav>
  </body>
</html>
"#
    )
}

fn render_content_opf(
    input: &EpubBuildInput,
    chapters: &[(String, String, String, Option<String>)],
) -> String {
    let lang = if input.language.trim().is_empty() {
        "ja"
    } else {
        input.language.trim()
    };
    let modified = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();

    let mut manifest = String::new();
    manifest.push_str(
        "    <item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\" />\n",
    );
    manifest.push_str("    <item id=\"style\" href=\"style.css\" media-type=\"text/css\" />\n");

    let mut spine = String::new();
    for (item_id, href, _, _) in chapters {
        manifest.push_str(&format!(
            "    <item id=\"{}\" href=\"{}\" media-type=\"application/xhtml+xml\" />\n",
            escape_xml(item_id),
            escape_xml(href)
        ));
        spine.push_str(&format!("    <itemref idref=\"{}\" />\n", escape_xml(item_id)));
    }

    for (idx, img) in input.images.iter().enumerate() {
        manifest.push_str(&format!(
            "    <item id=\"img_{:04}\" href=\"{}\" media-type=\"{}\" />\n",
            idx + 1,
            escape_xml(&img.epub_href),
            escape_xml(&img.mime_type)
        ));
    }

    let creator_xml = if input.author.trim().is_empty() {
        String::new()
    } else {
        format!(
            "    <dc:creator>{}</dc:creator>\n",
            escape_xml(input.author.trim())
        )
    };
    let desc_xml = if input.description.trim().is_empty() {
        String::new()
    } else {
        format!(
            "    <dc:description>{}</dc:description>\n",
            escape_xml(input.description.trim())
        )
    };

    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="pub-id" xml:lang="{lang_esc}">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="pub-id">{id_esc}</dc:identifier>
    <dc:title>{title_esc}</dc:title>
{creator_xml}    <dc:language>{lang_esc}</dc:language>
{desc_xml}    <dc:source>{src_esc}</dc:source>
    <meta property="dcterms:modified">{modified}</meta>
  </metadata>
  <manifest>
{manifest}  </manifest>
  <spine page-progression-direction="rtl">
{spine}  </spine>
</package>
"#,
        lang_esc = escape_xml(lang),
        id_esc = escape_xml(&input.identifier),
        title_esc = escape_xml(input.title.trim()),
        src_esc = escape_xml(input.source_url.trim()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use zip::ZipArchive;

    fn sample_input(include_notes: bool) -> EpubBuildInput {
        EpubBuildInput {
            identifier: "urn:kyaru:webnovel:hameln:432227".to_string(),
            title: "テスト小説".to_string(),
            author: "作者名".to_string(),
            description: "あらすじテスト".to_string(),
            source_url: "https://syosetu.org/novel/432227/".to_string(),
            language: "ja".to_string(),
            include_notes,
            chapters: vec![
                EpubChapterInput {
                    chapter_number: 1,
                    title: "第一話　始まり".to_string(),
                    arc: Some("第一章".to_string()),
                    source_url: "https://syosetu.org/novel/432227/1.html".to_string(),
                    preface_html: Some("<p>前書きです。</p>".to_string()),
                    body_html: "<p>本文<ruby>漢字<rt>かんじ</rt></ruby>。</p>".to_string(),
                    afterword_html: Some("<p>後書きです。</p>".to_string()),
                },
                EpubChapterInput {
                    chapter_number: 2,
                    title: "第二話　続き".to_string(),
                    arc: Some("第一章".to_string()),
                    source_url: "https://syosetu.org/novel/432227/2.html".to_string(),
                    preface_html: None,
                    body_html: "<p>第二話の本文。</p>".to_string(),
                    afterword_html: None,
                },
            ],
            image_url_to_href: HashMap::new(),
            images: Vec::new(),
        }
    }

    #[test]
    fn builds_valid_epub3_with_uncompressed_mimetype_and_rtl_spine() {
        let bytes = build_webnovel_epub(&sample_input(true)).expect("epub build");
        let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("valid zip");

        let first = archive.by_index(0).expect("first entry");
        assert_eq!(first.name().expect("entry name").as_ref(), "mimetype");
        assert_eq!(first.compression(), CompressionMethod::Stored);
        drop(first);

        let mut opf = String::new();
        archive
            .by_name("OEBPS/content.opf")
            .expect("opf")
            .read_to_string(&mut opf)
            .unwrap();
        assert!(opf.contains(r#"page-progression-direction="rtl""#));
        assert!(opf.contains("ch_0001.xhtml"));
        assert!(opf.contains("ch_0002.xhtml"));

        let mut ch1 = String::new();
        archive
            .by_name("OEBPS/ch_0001.xhtml")
            .expect("ch1")
            .read_to_string(&mut ch1)
            .unwrap();
        assert!(ch1.contains("wn-preface"));
        assert!(ch1.contains("前書きです。"));
        assert!(ch1.contains("wn-afterword"));
        assert!(ch1.contains("後書きです。"));
        assert!(ch1.contains("<ruby>漢字<rt>かんじ</rt></ruby>"));
    }

    #[test]
    fn omits_preface_and_afterword_when_toggle_is_false() {
        let bytes = build_webnovel_epub(&sample_input(false)).expect("epub build");
        let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("valid zip");
        let mut ch1 = String::new();
        archive
            .by_name("OEBPS/ch_0001.xhtml")
            .expect("ch1")
            .read_to_string(&mut ch1)
            .unwrap();
        assert!(!ch1.contains("wn-preface"));
        assert!(!ch1.contains("前書きです。"));
        assert!(!ch1.contains("wn-afterword"));
        assert!(ch1.contains("本文<ruby>漢字<rt>かんじ</rt></ruby>。"));
    }
}
