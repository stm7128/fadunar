use crate::core::{
    decode_html_entities, extract_template_tokens, sanitize_path_segment, strip_html_tags, WorkId,
    WorkMetadata,
};
use regex::Regex;
use serde::Serialize;
use std::path::Path;
use std::sync::LazyLock;

// DLsite HTML scraping regexes
static DLSITE_TITLE_CIRCLE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<title>.*?\[(.*?)\]\s*\|\s*DLsite.*?</title>").unwrap());
static DLSITE_WORK_NAME_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)<h1[^>]*id="work_name"[^>]*>(.*?)</h1>"#).unwrap());
static DLSITE_TITLE_NAME_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<title>(.*?)\s*\[.*?\]\s*\|\s*DLsite.*?</title>").unwrap());
static DLSITE_BRAND_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<span itemprop="brand" class="maker_name">\s*<a[^>]*>(.*?)</a>"#).unwrap()
});
static DLSITE_MAKER_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)<span class="maker_name">\s*<a[^>]*>(.*?)</a>"#).unwrap());
static DLSITE_AUTHOR_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<th>作者</th>\s*<td>(.*?)</td>").unwrap());
static DLSITE_REGIST_DATE_CELL_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<th>販売日</th>\s*<td>(.*?)</td>").unwrap());
static JAPANESE_DATE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{4})年(\d{1,2})月(\d{1,2})日").unwrap());
static DLSITE_CV_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<th>声優</th>\s*<td>(.*?)</td>").unwrap());
static DLSITE_GENRE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<th>ジャンル</th>\s*<td>(.*?)</td>").unwrap());
static DLSITE_SERIES_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<th>シリーズ名</th>\s*<td>(.*?)</td>").unwrap());

// FANZA HTML scraping regexes
static FANZA_TITLE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<title>(.*)\(([^()]+)\)｜FANZA同人</title>").unwrap());
static FANZA_TITLE_FALLBACK_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<title>(.*?)</title>").unwrap());
static FANZA_AUTHOR_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?s)<dt>原画</dt>\s*<dd>(.*?)</dd>|<dt>著者</dt>\s*<dd>(.*?)</dd>|<dt>作者</dt>\s*<dd>(.*?)</dd>",
    )
    .unwrap()
});
static FANZA_DATE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<dt>配信開始日</dt>\s*<dd>(.*?)</dd>").unwrap());
static FANZA_GENRE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<dt>ジャンル</dt>\s*<dd>(.*?)</dd>").unwrap());
static FANZA_CV_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<dt>声優</dt>\s*<dd>(.*?)</dd>").unwrap());
static FANZA_SERIES_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<dt>シリーズ名</dt>\s*<dd>(.*?)</dd>").unwrap());
static LD_JSON_SCRIPT_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?is)<script\s+(?:[^>]*\s+)?type\s*=\s*(?:"application/ld\+json"|'application/ld\+json'|application/ld\+json)(?:\s[^>]*)?>(.*?)</script\s*>"#,
    )
    .unwrap()
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum MetadataIssueKind {
    NetworkOrTimeout,
    HttpStatus(u16),
    AgeGateOrBlocked,
    NotFoundPage,
    CoreParseMiss,
    TemplateFieldsMissing(Vec<String>),
}

impl MetadataIssueKind {
    pub fn to_user_message(&self) -> String {
        match self {
            MetadataIssueKind::NetworkOrTimeout => {
                String::from("通信エラーまたはタイムアウト")
            }
            MetadataIssueKind::HttpStatus(code) => format!("HTTPエラー ({code})"),
            MetadataIssueKind::AgeGateOrBlocked => {
                String::from("年齢確認・ブロックページを検出")
            }
            MetadataIssueKind::NotFoundPage => String::from("作品ページが見つかりません"),
            MetadataIssueKind::CoreParseMiss => {
                String::from("作品名またはサークル名を取得できませんでした")
            }
            MetadataIssueKind::TemplateFieldsMissing(tokens) => {
                format!("テンプレート項目が未取得: {}", tokens.join(", "))
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedWorkFields {
    pub circle: Option<String>,
    pub author: Option<String>,
    pub title: Option<String>,
    pub date: Option<String>,
    pub cv: Option<String>,
    pub genre: Option<String>,
    pub series: Option<String>,
}

impl ParsedWorkFields {
    pub fn into_work_metadata(self) -> WorkMetadata {
        WorkMetadata {
            circle: self
                .circle
                .unwrap_or_else(|| String::from("UnknownCircle")),
            author: self
                .author
                .unwrap_or_else(|| String::from("UnknownAuthor")),
            title: self.title.unwrap_or_default(),
            date: self.date.unwrap_or_else(|| String::from("UnknownDate")),
            cv: self.cv.unwrap_or_default(),
            genre: self.genre.unwrap_or_default(),
            series: self.series.unwrap_or_default(),
        }
    }
}

fn normalize_field(value: impl AsRef<str>) -> Option<String> {
    let trimmed = value.as_ref().trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn normalize_valid_ld_field(raw: &str) -> Option<String> {
    normalize_field(decode_html_entities(raw)).filter(|s| !sanitize_path_segment(s).is_empty())
}

#[derive(Default)]
struct FanzaLdJsonFields {
    product_title: Option<String>,
    product_circle: Option<String>,
    breadcrumb_title: Option<String>,
    breadcrumb_circle: Option<String>,
}

fn clean_ld_json_payload(raw: &str) -> &str {
    let mut s = raw.trim();
    for prefix in ["//<![CDATA[", "<![CDATA["] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim_start();
            break;
        }
    }
    for suffix in ["//]]>", "]]>"] {
        if let Some(rest) = s.strip_suffix(suffix) {
            s = rest.trim_end();
            break;
        }
    }
    s.trim_end_matches(';').trim_end()
}

fn extract_fanza_ld_json_fields(html: &str) -> FanzaLdJsonFields {
    let mut fields = FanzaLdJsonFields::default();

    for cap in LD_JSON_SCRIPT_REGEX.captures_iter(html) {
        let cleaned = clean_ld_json_payload(&cap[1]);
        let Ok(value) = serde_json::from_str::<serde_json::Value>(cleaned) else {
            continue;
        };
        if !value.is_object() {
            continue;
        }

        match value.get("@type").and_then(|v| v.as_str()) {
            Some("Product") => {
                if fields.product_title.is_none() {
                    fields.product_title = value
                        .get("name")
                        .and_then(|v| v.as_str())
                        .and_then(normalize_valid_ld_field);
                }
                if fields.product_circle.is_none() {
                    fields.product_circle = value
                        .get("brand")
                        .and_then(|b| b.get("name"))
                        .and_then(|v| v.as_str())
                        .and_then(normalize_valid_ld_field);
                }
            }
            Some("BreadcrumbList") => {
                let Some(items) = value.get("itemListElement").and_then(|v| v.as_array()) else {
                    continue;
                };
                for entry in items {
                    let Some(item) = entry.get("item") else {
                        continue;
                    };
                    let Some(id) = item.get("@id").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let Some(name_raw) = item.get("name").and_then(|v| v.as_str()) else {
                        continue;
                    };

                    if fields.breadcrumb_circle.is_none() && id.contains("article=maker") {
                        fields.breadcrumb_circle = normalize_valid_ld_field(name_raw);
                    }
                    if fields.breadcrumb_title.is_none() && id.contains("/detail/=/cid=") {
                        fields.breadcrumb_title = normalize_valid_ld_field(name_raw);
                    }
                }
            }
            _ => {}
        }
    }

    fields
}

fn extract_fanza_title_tag(html: &str) -> (Option<String>, Option<String>) {
    if let Some(caps) = FANZA_TITLE_REGEX.captures(html) {
        (
            normalize_field(strip_html_tags(&caps[1]).trim()),
            normalize_field(strip_html_tags(&caps[2])),
        )
    } else if let Some(cap) = FANZA_TITLE_FALLBACK_REGEX.captures(html) {
        let full_title = strip_html_tags(&cap[1]);
        let cleaned = full_title.replace("｜FANZA同人", "");
        (normalize_field(cleaned), None)
    } else {
        (None, None)
    }
}

fn capture_stripped(regex: &Regex, html: &str) -> Option<String> {
    regex
        .captures(html)
        .and_then(|cap| normalize_field(strip_html_tags(&cap[1])))
}

pub fn parse_dlsite_ajax_json(
    rj_code: &str,
    json_text: &str,
) -> Result<ParsedWorkFields, MetadataIssueKind> {
    let json: serde_json::Value =
        serde_json::from_str(json_text).map_err(|_| MetadataIssueKind::CoreParseMiss)?;

    let product_info = if let Some(arr) = json.get(rj_code).and_then(|v| v.as_array()) {
        arr.first()
    } else {
        json.get(rj_code).filter(|v| v.is_object())
    };

    let Some(info) = product_info else {
        return Err(MetadataIssueKind::NotFoundPage);
    };

    let circle = info
        .get("maker_name")
        .and_then(|m| m.as_str())
        .and_then(|s| normalize_field(decode_html_entities(s)));
    let title = info
        .get("work_name")
        .and_then(|w| w.as_str())
        .and_then(|s| normalize_field(decode_html_entities(s)));
    let date = info
        .get("regist_date")
        .and_then(|d| d.as_str())
        .and_then(|s| s.split(' ').next())
        .and_then(normalize_field);

    Ok(ParsedWorkFields {
        circle,
        title,
        date,
        ..Default::default()
    })
}

pub fn parse_dlsite_html(
    final_url: &str,
    html: &str,
) -> Result<ParsedWorkFields, MetadataIssueKind> {
    let url_lower = final_url.to_ascii_lowercase();
    let html_lower = html.to_ascii_lowercase();
    if url_lower.contains("/age_check/")
        || url_lower.contains("age_check")
        || html.contains("年齢認証")
        || html.contains("18歳未満")
        || html_lower.contains("age_check")
    {
        return Err(MetadataIssueKind::AgeGateOrBlocked);
    }

    if html.contains("該当する作品が見つかりません")
        || html.contains("お探しのページは見つかりません")
        || html.contains("404 Not Found")
    {
        return Err(MetadataIssueKind::NotFoundPage);
    }

    let title = capture_stripped(&DLSITE_WORK_NAME_REGEX, html)
        .or_else(|| capture_stripped(&DLSITE_TITLE_NAME_REGEX, html));

    let circle = capture_stripped(&DLSITE_TITLE_CIRCLE_REGEX, html)
        .or_else(|| capture_stripped(&DLSITE_BRAND_REGEX, html))
        .or_else(|| capture_stripped(&DLSITE_MAKER_REGEX, html));

    let author = capture_stripped(&DLSITE_AUTHOR_REGEX, html);
    let date = capture_stripped(&DLSITE_REGIST_DATE_CELL_REGEX, html).and_then(|raw| {
        if let Some(caps) = JAPANESE_DATE_REGEX.captures(&raw) {
            let y: u32 = caps[1].parse().ok()?;
            let m: u32 = caps[2].parse().ok()?;
            let d: u32 = caps[3].parse().ok()?;
            Some(format!("{y:04}-{m:02}-{d:02}"))
        } else {
            normalize_field(raw)
        }
    });
    let cv = capture_stripped(&DLSITE_CV_REGEX, html);
    let genre = capture_stripped(&DLSITE_GENRE_REGEX, html);
    let series = capture_stripped(&DLSITE_SERIES_REGEX, html);

    Ok(ParsedWorkFields {
        circle,
        author,
        title,
        date,
        cv,
        genre,
        series,
    })
}

pub fn parse_fanza_html(
    final_url: &str,
    html: &str,
) -> Result<ParsedWorkFields, MetadataIssueKind> {
    let url_lower = final_url.to_ascii_lowercase();
    let html_lower = html.to_ascii_lowercase();
    if url_lower.contains("/age_check/")
        || url_lower.contains("age_check")
        || html.contains("年齢認証")
        || html.contains("あなたは18歳以上ですか")
        || html_lower.contains("age_check")
    {
        return Err(MetadataIssueKind::AgeGateOrBlocked);
    }

    if html.contains("指定されたページが見つかりません") || html.contains("404 Not Found") {
        return Err(MetadataIssueKind::NotFoundPage);
    }

    let ld_fields = extract_fanza_ld_json_fields(html);
    let mut title = ld_fields.product_title.or(ld_fields.breadcrumb_title);
    let mut circle = ld_fields.product_circle.or(ld_fields.breadcrumb_circle);

    if title.is_none() || circle.is_none() {
        let (tag_title, tag_circle) = extract_fanza_title_tag(html);
        title = title.or(tag_title);
        circle = circle.or(tag_circle);
    }

    let author = FANZA_AUTHOR_REGEX.captures(html).and_then(|cap| {
        let extracted = cap
            .get(1)
            .or_else(|| cap.get(2))
            .or_else(|| cap.get(3))
            .map_or("", |m| m.as_str());
        normalize_field(strip_html_tags(extracted))
    });

    let date = capture_stripped(&FANZA_DATE_REGEX, html).and_then(|parsed| {
        parsed
            .split(' ')
            .next()
            .map(|d| d.replace('/', "-"))
            .and_then(normalize_field)
    });
    let genre = capture_stripped(&FANZA_GENRE_REGEX, html);
    let cv = capture_stripped(&FANZA_CV_REGEX, html);
    let series = capture_stripped(&FANZA_SERIES_REGEX, html);

    Ok(ParsedWorkFields {
        circle,
        author,
        title,
        date,
        cv,
        genre,
        series,
    })
}

pub fn merge_dlsite_fields(
    ajax: Option<ParsedWorkFields>,
    html: Option<ParsedWorkFields>,
) -> ParsedWorkFields {
    let ajax = ajax.unwrap_or_default();
    let html = html.unwrap_or_default();

    ParsedWorkFields {
        title: ajax.title.or(html.title),
        circle: ajax.circle.or(html.circle),
        date: ajax.date.or(html.date),
        author: html.author.or(ajax.author),
        cv: html.cv.or(ajax.cv),
        genre: html.genre.or(ajax.genre),
        series: html.series.or(ajax.series),
    }
}

fn is_valid_segment(value: &Option<String>) -> bool {
    value
        .as_deref()
        .map(|s| !sanitize_path_segment(s).is_empty())
        .unwrap_or(false)
}

pub fn evaluate_completeness(
    fields: &ParsedWorkFields,
    template: &str,
) -> Result<(), MetadataIssueKind> {
    if !is_valid_segment(&fields.title) || !is_valid_segment(&fields.circle) {
        return Err(MetadataIssueKind::CoreParseMiss);
    }

    let mut missing = Vec::new();
    for token in extract_template_tokens(template) {
        let satisfied = match token {
            "$TITLE" | "$CIRCLE" | "$ID" => true,
            "$AUTHOR" => is_valid_segment(&fields.author) || is_valid_segment(&fields.circle),
            "$DATE" => is_valid_segment(&fields.date),
            "$CV" => is_valid_segment(&fields.cv),
            "$GENRE" => is_valid_segment(&fields.genre),
            "$SERIES" => is_valid_segment(&fields.series),
            _ => true,
        };
        if !satisfied {
            missing.push(token.to_string());
        }
    }

    if missing.is_empty() {
        Ok(())
    } else {
        Err(MetadataIssueKind::TemplateFieldsMissing(missing))
    }
}

pub fn build_fallback_metadata(file_name: &str, work_id: &WorkId) -> WorkMetadata {
    let raw_stem = Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .unwrap_or("");
    let stem = if raw_stem.eq_ignore_ascii_case(".zip") {
        ""
    } else {
        raw_stem
    };

    let id_str = work_id.as_str();
    let fallback_title = if stem.is_empty() {
        id_str.to_string()
    } else if stem
        .to_ascii_lowercase()
        .contains(&id_str.to_ascii_lowercase())
    {
        stem.to_string()
    } else {
        format!("{stem} [{id_str}]")
    };

    WorkMetadata::new(&fallback_title)
}
